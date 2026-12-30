package main

import (
	"errors"
	"net"
	"net/netip"
	"sync/atomic"

	"golang.zx2c4.com/wireguard/conn"
)

// For an on-machine peer, neither end should listen on the LAN. On Windows,
// opening the normal wildcard sockets from each temporary test binary also
// triggers a new firewall prompt for every path. Real VPNs retain WireGuard's
// native transport and authenticated endpoint roaming.
func bindForEndpoint(ip netip.Addr) conn.Bind {
	if ip.IsLoopback() {
		return newLocalBind(ip.Is6())
	}
	return conn.NewDefaultBind()
}

type localBind struct {
	conn.Bind
	ipv6 bool
	udp  atomic.Pointer[net.UDPConn]
}

func newLocalBind(ipv6 bool) *localBind {
	return &localBind{Bind: conn.NewDefaultBind(), ipv6: ipv6}
}

func (l *localBind) BatchSize() int { return 1 }

func (l *localBind) Open(port uint16) ([]conn.ReceiveFunc, uint16, error) {
	network, ip := "udp4", net.IPv4(127, 0, 0, 1)
	if l.ipv6 {
		network, ip = "udp6", net.IPv6loopback
	}
	u, err := net.ListenUDP(network, &net.UDPAddr{IP: ip, Port: int(port)})
	if err != nil {
		return nil, 0, err
	}
	if !l.udp.CompareAndSwap(nil, u) {
		u.Close()
		return nil, 0, conn.ErrBindAlreadyOpen
	}
	read := func(b [][]byte, sizes []int, eps []conn.Endpoint) (int, error) {
		n, addr, err := u.ReadFromUDPAddrPort(b[0])
		if err != nil {
			return 0, err
		}
		if !addr.Addr().IsLoopback() {
			return 0, errors.New("not local")
		}
		ep, err := l.ParseEndpoint(addr.String())
		if err != nil {
			return 0, err
		}
		sizes[0], eps[0] = n, ep
		return 1, nil
	}
	return []conn.ReceiveFunc{read}, uint16(u.LocalAddr().(*net.UDPAddr).Port), nil
}

func (l *localBind) Close() error {
	if u := l.udp.Swap(nil); u != nil {
		return u.Close()
	}
	return nil
}

func (l *localBind) Send(b [][]byte, dst conn.Endpoint) error {
	ap, err := netip.ParseAddrPort(dst.DstToString())
	if err != nil || !ap.Addr().IsLoopback() || ap.Addr().Is6() != l.ipv6 {
		return errors.New("not local")
	}
	u := l.udp.Load()
	if u == nil {
		return net.ErrClosed
	}
	for _, buf := range b {
		if _, err = u.WriteToUDPAddrPort(buf, ap); err != nil {
			return err
		}
	}
	return nil
}
