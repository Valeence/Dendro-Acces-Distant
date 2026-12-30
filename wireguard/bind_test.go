package main

import (
	"errors"
	"net"
	"net/netip"
	"testing"
)

func TestLoopbackTransport(t *testing.T) {
	for _, host := range []string{"127.0.0.1", "::1"} {
		t.Run(host, func(t *testing.T) {
			ip := netip.MustParseAddr(host)
			b, ok := bindForEndpoint(ip).(*localBind)
			if !ok || b.ipv6 != ip.Is6() {
				t.Fatal("local peer would open the system-wide WireGuard sockets")
			}
			if ip.Is6() {
				probe, err := net.ListenUDP("udp6", &net.UDPAddr{IP: net.IPv6loopback})
				if err != nil {
					t.Skipf("IPv6 loopback unavailable: %v", err)
				}
				probe.Close()
			}
			reads, port, err := b.Open(0)
			if err != nil {
				t.Fatal(err)
			}
			defer b.Close()
			want := netip.AddrPortFrom(ip, port)
			got := b.udp.Load().LocalAddr().(*net.UDPAddr).AddrPort()
			if len(reads) != 1 || port == 0 || got != want {
				t.Fatalf("listening on %s instead of %s", got, want)
			}
			ep, err := b.ParseEndpoint(want.String())
			if err != nil {
				t.Fatal(err)
			}
			if err = b.Close(); err != nil {
				t.Fatal(err)
			}
			if err = b.Send([][]byte{{1}}, ep); !errors.Is(err, net.ErrClosed) {
				t.Fatalf("send after close: %v", err)
			}
		})
	}
	for _, host := range []string{"192.168.10.2", "fd00::1", "2001:db8::1"} {
		if _, ok := bindForEndpoint(netip.MustParseAddr(host)).(*localBind); ok {
			t.Fatalf("real VPN peer %s needs the native transport", host)
		}
	}
}
