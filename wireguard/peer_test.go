// Local-only integration fixture. No shell, disk or operating system user
// access. The fake Mac only echoes PTY input and serves a memory filesystem.
package main

import (
	"bufio"
	"bytes"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/netip"
	"os"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/pkg/sftp"
	"golang.org/x/crypto/ssh"
	"golang.zx2c4.com/wireguard/device"
	"golang.zx2c4.com/wireguard/tun/netstack"
	"golang.zx2c4.com/wireguard/wgctrl/wgtypes"
)

func TestValidation(t *testing.T) {
	r := request{Address: "10.10.0.2", Target: "10.10.0.1", Port: 22}
	if _, _, ok := r.validate(); !ok {
		t.Fatal("IPv4")
	}
	for _, ip := range []string{"127.0.0.1", "1.1.1.1", "169.254.1.1", "::", "10.10.0.2", "::ffff:10.10.0.1", "10.10.0.1\nallowed_ip=1.1.1.1/32"} {
		r.Target = ip
		if _, _, ok := r.validate(); ok {
			t.Fatal(ip)
		}
	}
	r.Address = "fd00::2"
	r.Target = "fd00::1"
	if _, _, ok := r.validate(); !ok {
		t.Fatal("IPv6")
	}
	var out bytes.Buffer
	serve(strings.NewReader("{\"op\":\"exec\"}\n"), &out)
	if !strings.Contains(out.String(), "request") {
		t.Fatal("request")
	}
}

// A closed pipe is the only sign of a quit or a disconnection. The Mac must
// then receive the last bytes and see the connection end, or it would keep the
// shells and their commands. An absent Mac must not hold the worker back.
func TestEndReachesTheMac(t *testing.T) {
	for _, absent := range []bool{false, true} {
		mac, _ := wgtypes.GeneratePrivateKey()
		pc, _ := wgtypes.GeneratePrivateKey()
		tun, stack, err := netstack.CreateNetTUN([]netip.Addr{netip.MustParseAddr("10.217.5.1")}, nil, 1280)
		if err != nil {
			t.Fatal(err)
		}
		bind := newLocalBind(false)
		dev := device.NewDevice(tun, bind, device.NewLogger(device.LogLevelSilent, ""))
		public := pc.PublicKey()
		if err = dev.IpcSet(fmt.Sprintf("private_key=%x\npublic_key=%x\nallowed_ip=10.217.5.2/32\n", mac[:], public[:])); err != nil {
			t.Fatal(err)
		}
		if err = dev.Up(); err != nil {
			t.Fatal(err)
		}
		listener, err := stack.ListenTCPAddrPort(netip.MustParseAddrPort("10.217.5.1:22"))
		if err != nil {
			t.Fatal(err)
		}
		ended := make(chan string, 1)
		go func() {
			c, e := listener.Accept()
			if e != nil {
				return
			}
			_, _ = io.WriteString(c, "ready\n")
			b, e := io.ReadAll(c)
			ended <- fmt.Sprint(string(b), " ", e)
			_ = c.Close()
		}()
		in, feed := io.Pipe()
		result, out := io.Pipe()
		left := make(chan struct{})
		go func() { serve(in, out); close(left) }()
		data, _ := json.Marshal(request{Op: "open", Endpoint: bind.udp.Load().LocalAddr().String(), Peer: mac.PublicKey().String(),
			Imported: pc.String(), Address: "10.217.5.2", Target: "10.217.5.1", Port: 22})
		go func() { _, _ = feed.Write(append(data, '\n')) }()
		lines := bufio.NewReader(result)
		for _, expected := range []string{"{", "ready"} {
			if s, _ := lines.ReadString('\n'); !strings.HasPrefix(s, expected) || strings.Contains(s, "error") {
				t.Fatal(s)
			}
		}
		if absent {
			dev.Close()
		}
		_, _ = io.WriteString(feed, "last words")
		_ = feed.Close()
		_ = result.Close()
		select {
		case <-left:
		case <-time.After(goodbye + time.Second):
			t.Fatal("the worker stays")
		}
		if !absent {
			select {
			case s := <-ended:
				if s != "last words <nil>" {
					t.Fatal(s)
				}
			case <-time.After(time.Second):
				t.Fatal("the Mac still holds the connection")
			}
			dev.Close()
		}
	}
}
func TestPrivatePeer(t *testing.T) {
	client, err := wgtypes.ParseKey(os.Getenv("DENDRO_TEST_PUBLIC"))
	if err != nil {
		t.Skip("start via the Rust integration test")
	}
	key, err := wgtypes.GeneratePrivateKey()
	if err != nil {
		t.Fatal(err)
	}
	tun, stack, err := netstack.CreateNetTUN([]netip.Addr{netip.MustParseAddr("10.217.5.1")}, nil, 1280)
	if err != nil {
		t.Fatal(err)
	}
	bind := newLocalBind(false)
	dev := device.NewDevice(tun, bind, device.NewLogger(device.LogLevelSilent, ""))
	defer dev.Close()
	if err = dev.IpcSet(fmt.Sprintf("private_key=%x\npublic_key=%x\nallowed_ip=10.217.5.2/32\n", key[:], client[:])); err != nil {
		t.Fatal(err)
	}
	if err = dev.Up(); err != nil {
		t.Fatal(err)
	}
	listener, err := stack.ListenTCPAddrPort(netip.MustParseAddrPort("10.217.5.1:22"))
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	silent, err := stack.ListenTCPAddrPort(netip.MustParseAddrPort("10.217.5.1:23"))
	if err != nil {
		t.Fatal(err)
	}
	defer silent.Close()
	go func() {
		for {
			c, e := silent.Accept()
			if e != nil {
				return
			}
			_, _ = io.WriteString(c, "SSH-2.0-asleep\r\n")
		}
	}()
	_, private, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	host, err := ssh.NewSignerFromKey(private)
	if err != nil {
		t.Fatal(err)
	}
	config := &ssh.ServerConfig{PasswordCallback: func(meta ssh.ConnMetadata, pw []byte) (*ssh.Permissions, error) {
		if meta.User() == "fixture" && string(pw) == "testing-only" {
			return nil, nil
		}
		return nil, errors.New("reject")
	}}
	config.PublicKeyCallback = func(meta ssh.ConnMetadata, presented ssh.PublicKey) (*ssh.Permissions, error) {
		grant.Lock()
		defer grant.Unlock()
		if meta.User() == "fixture" && bytes.Equal(presented.Marshal(), grant.key) {
			return nil, nil
		}
		return nil, errors.New("unpaired")
	}
	config.AddHostKey(host)
	fmt.Println(bind.udp.Load().LocalAddr().String(), key.PublicKey().String(), ssh.FingerprintSHA256(host.PublicKey()))
	if os.Getenv("DENDRO_TEST_LAN") == "1" {
		direct, err := net.Listen("tcp4", "127.0.0.1:0")
		if err != nil {
			t.Fatal(err)
		}
		defer direct.Close()
		fmt.Println(direct.Addr().(*net.TCPAddr).Port)
		go func() {
			for {
				c, err := direct.Accept()
				if err != nil {
					return
				}
				go func() {
					serveFake(c, config)
					fmt.Println("local-closed")
				}()
			}
		}()
	}
	go func() {
		for {
			c, e := listener.Accept()
			if e != nil {
				return
			}
			go func() {
				serveFake(c, config)
				fmt.Println("closed")
			}()
		}
	}()
	_, _ = io.Copy(io.Discard, os.Stdin)
}
func serveFake(c net.Conn, cfg *ssh.ServerConfig) {
	defer c.Close()
	_ = c.SetDeadline(time.Now().Add(60 * time.Second))
	server, chans, requests, e := ssh.NewServerConn(c, cfg)
	if e != nil {
		return
	}
	defer server.Close()
	go ssh.DiscardRequests(requests)
	for req := range chans {
		if req.ChannelType() != "session" {
			req.Reject(ssh.Prohibited, "session only")
			continue
		}
		ch, requests, err := req.Accept()
		if err != nil {
			continue
		}
		go fakeChannel(ch, requests)
	}
}

// Model a single authorized public key in memory. Never execute the supplied script.
var grant struct {
	sync.Mutex
	key []byte
}

func updateGrant(script []byte) bool {
	lines := strings.SplitN(string(script), "\n", 3)
	if len(lines) != 3 || (!strings.HasPrefix(lines[1], "entry='from=\"10.217.5.2\",restrict,pty ssh-ed25519 ") && !strings.HasPrefix(lines[1], "entry='from=\"192.168.9.7\",restrict,pty ssh-ed25519 ")) || !strings.HasSuffix(lines[1], " Dendro-App'") {
		return false
	}
	entry := strings.TrimSuffix(strings.TrimPrefix(lines[1], "entry='"), "'")
	pub, _, _, _, err := ssh.ParseAuthorizedKey([]byte(entry))
	if err != nil {
		return false
	}
	grant.Lock()
	defer grant.Unlock()
	switch lines[0] {
	case "action=add":
		if grant.key != nil && !bytes.Equal(grant.key, pub.Marshal()) {
			return false
		}
		grant.key = pub.Marshal()
	case "action=remove":
		if !bytes.Equal(grant.key, pub.Marshal()) {
			return false
		}
		grant.key = nil
	default:
		return false
	}
	return true
}
func fakeChannel(ch ssh.Channel, requests <-chan *ssh.Request) {
	defer ch.Close()
	for r := range requests {
		switch r.Type {
		case "pty-req", "window-change":
			r.Reply(true, nil)
		case "shell":
			r.Reply(true, nil)
			go ssh.DiscardRequests(requests)
			io.Copy(ch, ch)
			return
		case "exec":
			// Recognize fixed power operations, never execute anything.
			if len(r.Payload) > 4 && strings.HasPrefix(string(r.Payload[4:]), "/bin/sh -c '[ \"$(/usr/bin/uname -s)\" = Darwin ]") {
				command := string(r.Payload[4:])
				if strings.Contains(command, "testing-only") || !strings.Contains(command, "/usr/bin/sudo -k -S") ||
					!(strings.HasSuffix(command, "/sbin/shutdown -r now'") ||
						(strings.Contains(command, "/bin/date -r 1800003600") && strings.HasSuffix(command, "/usr/bin/pmset schedule wakeorpoweron \"$stamp\" Dendro'"))) {
					r.Reply(false, nil)
					return
				}
				r.Reply(true, nil)
				line, _ := io.ReadAll(io.LimitReader(ch, 80))
				switch string(line) {
				case "testing-only\n":
					ch.SendRequest("exit-status", false, []byte{0, 0, 0, 0})
				case "no-status\n":
					return
				default:
					ch.SendRequest("exit-status", false, []byte{0, 0, 0, 1})
				}
				return
			}
			const chartCommand = "exec \"$HOME/Applications/Dendro Ecran.app/Contents/MacOS/DendroScreen\" --relay "
			if len(r.Payload) > 4 && strings.HasPrefix(string(r.Payload[4:]), chartCommand) {
				match := chartArgs.FindStringSubmatch(strings.TrimPrefix(string(r.Payload[4:]), chartCommand))
				if match != nil {
					r.Reply(true, nil)
					go ssh.DiscardRequests(requests)
					testDisplay(ch, match[1], match[5])
					return
				}
			}
			if !bytes.Contains(r.Payload, []byte("/bin/sh -s")) {
				r.Reply(false, nil)
				return
			}
			r.Reply(true, nil)
			script, _ := io.ReadAll(io.LimitReader(ch, 8192))
			if bytes.HasPrefix(script, []byte("action=")) && updateGrant(script) {
				io.WriteString(ch, "dendro-key-ok\n")
				ch.SendRequest("exit-status", false, []byte{0, 0, 0, 0})
				return
			}
			if !bytes.Contains(script, []byte("sw_vers")) || !bytes.Contains(script, []byte("vm_stat")) || bytes.Contains(script, []byte("/^PhysMem:")) {
				return
			}
			io.WriteString(ch, "os=15.4\nname=Mac de test\nchip=Test\nram=8589934592\ncpu=23.5\ncores=8\nuptime=3582\ndisk=100000\nfree=20000\n")
			io.WriteString(ch, "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages wired down: 32768.\nPages purgeable: 4096.\nFile-backed pages: 380000.\nAnonymous pages: 69632.\nPages occupied by compressor: 0.\n")
			ch.SendRequest("exit-status", false, []byte{0, 0, 0, 0})
			return
		case "subsystem":
			if !bytes.HasSuffix(r.Payload, []byte("sftp")) {
				r.Reply(false, nil)
				return
			}
			r.Reply(true, nil)
			srv := sftp.NewRequestServer(ch, sftp.InMemHandler())
			defer srv.Close()
			_ = srv.Serve()
			return
		default:
			r.Reply(false, nil)
		}
	}
}
