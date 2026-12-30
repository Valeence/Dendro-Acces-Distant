// Dendro.WireGuard, helper éphémère. Le seul transport applicatif est un
// flux TCP dans la pile réseau privée. Aucune carte virtuelle, route ou
// configuration DNS n'est installée dans Windows. Pas de socket de contrôle.
package main

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/netip"
	"os"
	"runtime"
	"strconv"
	"strings"
	"time"

	"dendro.local/wireguard/internal/identity"
	"golang.zx2c4.com/wireguard/device"
	"golang.zx2c4.com/wireguard/tun/netstack"
	"golang.zx2c4.com/wireguard/wgctrl/wgtypes"
)

// Time left to the Mac to close its side. An absent Mac never answers.
const goodbye = 1500 * time.Millisecond

type request struct {
	Op       string
	Endpoint string
	Peer     string
	Imported string
	Psk      string
	Address  string
	Target   string
	Port     uint16
}
type response struct {
	Public string `json:"public,omitempty"`
	Millis int64  `json:"millis,omitempty"`
	Error  string `json:"error,omitempty"`
}

// The end of each direction is signalled on its own.
type stream interface {
	net.Conn
	CloseWrite() error
}

func (r request) validate() (netip.Addr, netip.AddrPort, bool) {
	private := func(ip netip.Addr) bool {
		return ip.Zone() == "" && !ip.Is4In6() && (ip.IsPrivate() || netip.MustParsePrefix("100.64.0.0/10").Contains(ip))
	}
	a, _ := netip.ParseAddr(r.Address)
	b, _ := netip.ParseAddr(r.Target)
	return a, netip.AddrPortFrom(b, r.Port), r.Port != 0 && private(a) && private(b) && a != b && a.BitLen() == b.BitLen()
}
func resolve(ctx context.Context, address string) (netip.AddrPort, bool) {
	host, port, err := net.SplitHostPort(address)
	n, errNum := strconv.ParseUint(port, 10, 16)
	if err != nil || errNum != nil || n < 1 || len(host) == 0 || len(host) > 253 || strings.ContainsAny(host, " \t\r\n%/\\") {
		return netip.AddrPort{}, false
	}
	ips, err := net.DefaultResolver.LookupNetIP(ctx, "ip", host)
	if err == nil {
		for _, ip := range ips {
			ip = ip.Unmap()
			if ip.IsGlobalUnicast() || ip.IsLoopback() {
				return netip.AddrPortFrom(ip, uint16(n)), true
			}
		}
	}
	return netip.AddrPort{}, false
}

// The peer is allowed a single inner destination, even if the user's VPN
// also routes other subnets. No fallback to a host TCP socket.
func dial(ctx context.Context, r request, key wgtypes.Key) (stream, func(), string) {
	local, target, ok := r.validate()
	if !ok {
		return nil, nil, "address"
	}
	peer, err := wgtypes.ParseKey(r.Peer)
	if err != nil || peer == (wgtypes.Key{}) || peer == key.PublicKey() {
		return nil, nil, "peer"
	}
	psk := ""
	if r.Psk != "" {
		v, e := wgtypes.ParseKey(r.Psk)
		if e != nil || v == (wgtypes.Key{}) {
			return nil, nil, "psk"
		}
		psk = fmt.Sprintf("preshared_key=%x\n", v[:])
		clear(v[:])
	}
	endpoint, ok := resolve(ctx, r.Endpoint)
	if !ok {
		return nil, nil, "endpoint"
	}
	tun, stack, err := netstack.CreateNetTUN([]netip.Addr{local}, nil, 1280)
	if err != nil {
		return nil, nil, "wireguard"
	}
	dev := device.NewDevice(tun, bindForEndpoint(endpoint.Addr()), device.NewLogger(device.LogLevelSilent, ""))
	conf := fmt.Sprintf("private_key=%x\npublic_key=%x\n%sendpoint=%s\nallowed_ip=%s\npersistent_keepalive_interval=25\n",
		key[:], peer[:], psk, endpoint, netip.PrefixFrom(target.Addr(), target.Addr().BitLen()))
	clear(key[:])
	if dev.IpcSet(conf) != nil || dev.Up() != nil {
		dev.Close()
		return nil, nil, "wireguard"
	}
	tcp, err := stack.DialContextTCPAddrPort(ctx, target)
	if err != nil {
		dev.Close()
		return nil, nil, "unreachable"
	}
	return tcp, func() { tcp.Close(); dev.Close() }, ""
}

// The Mac stops the shells of a connection once it sees it end. Closing the
// device at once would drop the last bytes and the end of the stream with them.
func finish(tcp stream) {
	_ = tcp.CloseWrite()
	_ = tcp.SetReadDeadline(time.Now().Add(goodbye))
	_, _ = io.Copy(io.Discard, tcp)
}

func serve(in io.Reader, out io.Writer) {
	buf := bufio.NewReaderSize(in, 4096)
	enc := json.NewEncoder(out)
	fail := func(code string) { _ = enc.Encode(response{Error: code}) }
	line, err := buf.ReadSlice('\n')
	var r request
	if err != nil || json.Unmarshal(line, &r) != nil {
		fail("request")
		return
	}
	clear(line)
	if r.Op != "status" && r.Op != "create" && r.Op != "open" {
		fail("request")
		return
	}
	var k wgtypes.Key
	if r.Op == "open" && r.Imported != "" {
		k, err = wgtypes.ParseKey(r.Imported)
		if err != nil || k == (wgtypes.Key{}) {
			fail("config")
			return
		}
	} else {
		k, err = identity.Load(r.Op == "create")
	}
	if r.Op == "status" && os.IsNotExist(err) {
		_ = enc.Encode(response{})
		return
	}
	if err != nil {
		fail("identity")
		return
	}
	defer clear(k[:])
	if r.Op != "open" {
		_ = enc.Encode(response{Public: k.PublicKey().String()})
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), 12*time.Second)
	defer cancel()
	started := time.Now()
	tcp, closeConnection, code := dial(ctx, r, k)
	if code != "" {
		fail(code)
		return
	}
	defer closeConnection()
	if enc.Encode(response{Millis: time.Since(started).Milliseconds()}) != nil {
		return
	}
	// Le parent ferme les tubes à la déconnexion ou en cas de sortie inopinée.
	done := make(chan struct{}, 2)
	go func() { _, _ = io.Copy(tcp, buf); done <- struct{}{} }()
	go func() { _, _ = io.Copy(out, tcp); done <- struct{}{} }()
	<-done
	finish(tcp)
}

func main() {
	runtime.GOMAXPROCS(2)
	serve(os.Stdin, os.Stdout)
}
