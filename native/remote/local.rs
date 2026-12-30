//! Direct SSH only on the chosen, directly attached IPv4 network. No network
//! sweep, listening socket, gateway, public addresses or VPN fallback.
use super::{quick, timeout, Duration, Mode, Profile, Result};
use std::{
    net::{Ipv4Addr, Shutdown, SocketAddr},
    path::Path,
    time::Instant,
};
use tokio::net::{lookup_host, TcpSocket, TcpStream};
use windows_sys::Win32::{
    NetworkManagement::IpHelper::{
        GetBestInterface, GetBestRoute2, GetIfEntry, GetIpNetEntry2, IF_TYPE_ETHERNET_CSMACD,
        IF_TYPE_IEEE80211, MIB_IFROW, MIB_IPFORWARD_ROW2, MIB_IPNET_ROW2,
    },
    Networking::WinSock::{
        NlnsIncomplete, AF_INET, IN_ADDR, IN_ADDR_0, SOCKADDR_IN, SOCKADDR_INET,
    },
};

pub(super) fn host(value: &str) -> bool {
    if let Ok(ip) = value.parse::<Ipv4Addr>() {
        return ip.is_private();
    }
    let lower = value.to_ascii_lowercase();
    let Some(label) = lower.strip_suffix(".local") else {
        return false;
    };
    (1..=63).contains(&label.len())
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

// An endpoint may be a separate router. Only suggest it when we have a pin
// for the actual Mac. The host key must match before offering any login.
pub(super) fn suggestion(root: &Path) -> Result<Option<(Profile, String)>> {
    let Some(wg) = Profile::load(root, Mode::Wireguard)? else {
        return Ok(None);
    };
    let Some((name, _)) = wg.endpoint.rsplit_once(':') else {
        return Ok(None);
    };
    if !host(name) {
        return Ok(None);
    }
    let fp = match quick::pin(root, &wg) {
        Ok(v) => v,
        Err("unpaired") => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(Some((
        Profile {
            mode: Mode::Local,
            endpoint: String::new(),
            peer: String::new(),
            address: String::new(),
            target: name.to_ascii_lowercase(),
            port: wg.port,
            user: wg.user,
        },
        fp,
    )))
}

pub(super) fn linked_pin(root: &Path, p: &Profile) -> Result<Option<String>> {
    if p.mode != Mode::Local {
        return Ok(None);
    }
    Ok(suggestion(root)?
        .filter(|(candidate, _)| {
            candidate.target.eq_ignore_ascii_case(&p.target) && candidate.port == p.port
        })
        .map(|(_, fp)| fp))
}

fn same_network(ip: Ipv4Addr, source: Ipv4Addr, bits: u8) -> bool {
    if !ip.is_private() || !source.is_private() || ip == source || !(8..=30).contains(&bits) {
        return false;
    }
    let mask = u32::MAX << (32 - bits);
    let dst = u32::from(ip);
    let local = u32::from(source);
    // Do not dial a network/broadcast address even if the OS has a route to it.
    dst & mask == local & mask && dst & !mask != 0 && dst & !mask != !mask
}

struct Route {
    source: Ipv4Addr,
    prefix: u8,
    index: u32,
    address: SOCKADDR_INET,
}

fn route_for(ip: Ipv4Addr) -> Result<Route> {
    if !ip.is_private() {
        return Err("lan");
    }
    let raw = u32::from_ne_bytes(ip.octets());
    let mut index = 0;
    let addr = SOCKADDR_INET {
        Ipv4: SOCKADDR_IN {
            sin_family: AF_INET,
            sin_addr: IN_ADDR {
                S_un: IN_ADDR_0 { S_addr: raw },
            },
            ..Default::default()
        },
    };
    let mut route = MIB_IPFORWARD_ROW2::default();
    let mut source = SOCKADDR_INET::default();
    // IP Helper only reads the local Windows routing table. Pointers are valid
    // for the synchronous calls. Only read an IPv4 union after checking family.
    unsafe {
        if GetBestInterface(raw, &mut index) != 0 || index == 0 {
            return Err("lan");
        }
        let mut iface = MIB_IFROW {
            dwIndex: index,
            ..Default::default()
        };
        if GetIfEntry(&mut iface) != 0
            || !matches!(iface.dwType, IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211)
        {
            return Err("lan");
        }
        if GetBestRoute2(
            std::ptr::null(),
            index,
            std::ptr::null(),
            &addr,
            0,
            &mut route,
            &mut source,
        ) != 0
            || route.Loopback
            || route.InterfaceIndex != index
            || source.si_family != AF_INET
            || route.NextHop.si_family != AF_INET
            || route.NextHop.Ipv4.sin_addr.S_un.S_addr != 0
        {
            return Err("lan");
        }
        let src = Ipv4Addr::from(source.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes());
        if !same_network(ip, src, route.DestinationPrefix.PrefixLength) {
            return Err("lan");
        }
        Ok(Route {
            source: src,
            prefix: route.DestinationPrefix.PrefixLength,
            index,
            address: addr,
        })
    }
}

pub(super) fn source_for(ip: Ipv4Addr) -> Result<Ipv4Addr> {
    Ok(route_for(ip)?.source)
}

pub(super) fn broadcast_for(ip: Ipv4Addr) -> Result<(Ipv4Addr, Ipv4Addr)> {
    let route = route_for(ip)?;
    // same_network has already excluded host routes and invalid prefixes.
    let broadcast = Ipv4Addr::from(u32::from(ip) | (u32::MAX >> route.prefix));
    if !broadcast.is_private() {
        return Err("lan");
    }
    Ok((route.source, broadcast))
}

async fn destination(p: &Profile) -> Result<(Ipv4Addr, Ipv4Addr)> {
    if let Ok(ip) = p.target.parse::<Ipv4Addr>() {
        return Ok((ip, source_for(ip)?));
    }
    if !host(&p.target) {
        return Err("lan");
    }
    let fqdn = format!("{}.", p.target);
    let answers = lookup_host((fqdn.as_str(), p.port))
        .await
        .map_err(|_| "lan-name")?;
    let mut selected = None;
    for addr in answers {
        let SocketAddr::V4(v4) = addr else { continue };
        let ip = *v4.ip();
        if let Ok(src) = source_for(ip) {
            if selected.is_some_and(|(other, _)| other != ip) {
                return Err("lan-name");
            }
            selected = Some((ip, src));
        }
    }
    selected.ok_or("lan-name")
}

// The duplicate descriptor permits cancellation even if russh is still waiting
// for the greeting. Dropping it closes only this session's underlying stream.
pub(super) struct Direct {
    socket: std::net::TcpStream,
    pub(super) source: Ipv4Addr,
}
impl Direct {
    // Read the single neighbour already used by the authenticated TCP socket.
    // No address resolution, sweep or additional network traffic.
    pub(super) fn neighbour(&self) -> Option<(Ipv4Addr, [u8; 6])> {
        let SocketAddr::V4(peer) = self.socket.peer_addr().ok()? else {
            return None;
        };
        let ip = *peer.ip();
        let route = route_for(ip).ok()?;
        if route.source != self.source {
            return None;
        }
        let mut row = MIB_IPNET_ROW2 {
            InterfaceIndex: route.index,
            Address: route.address,
            ..Default::default()
        };
        // Windows fills this owned row synchronously.
        if unsafe { GetIpNetEntry2(&mut row) } != 0
            || row.State <= NlnsIncomplete
            || row.PhysicalAddressLength != 6
        {
            return None;
        }
        Some((ip, row.PhysicalAddress[..6].try_into().ok()?))
    }

    pub(super) fn close(&self) {
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}
impl Drop for Direct {
    fn drop(&mut self) {
        self.close()
    }
}

pub(super) async fn connect(p: &Profile) -> Result<(TcpStream, Direct, u64)> {
    if p.mode != Mode::Local {
        return Err("profile");
    }
    p.validate()?;
    timeout(Duration::from_secs(8), async {
        let start = Instant::now();
        // Only the test executable can substitute the isolated Go peer.
        #[cfg(test)]
        if let Some(mock) = super::tests::local_fixture(p) {
            let stream = TcpStream::connect(mock).await.map_err(|_| "lan-offline")?;
            return wrap(stream, Ipv4Addr::new(192, 168, 9, 7), start);
        }
        let (ip, source) = destination(p).await?;
        let socket = TcpSocket::new_v4().map_err(|_| "lan-offline")?;
        socket
            .bind(SocketAddr::from((source, 0)))
            .map_err(|_| "lan")?;
        let remote = SocketAddr::from((ip, p.port));
        let stream = socket.connect(remote).await.map_err(|_| "lan-offline")?;
        if stream.local_addr().map_err(|_| "lan")?.ip() != source
            || stream.peer_addr().map_err(|_| "lan")? != remote
            || source_for(ip)? != source
        {
            return Err("lan");
        }
        wrap(stream, source, start)
    })
    .await
    .map_err(|_| "lan-offline")?
}
fn wrap(stream: TcpStream, source: Ipv4Addr, start: Instant) -> Result<(TcpStream, Direct, u64)> {
    let _ = stream.set_nodelay(true);
    let socket = stream.into_std().map_err(|_| "lan-offline")?;
    let stream = TcpStream::from_std(socket.try_clone().map_err(|_| "lan-offline")?)
        .map_err(|_| "lan-offline")?;
    Ok((
        stream,
        Direct { socket, source },
        start.elapsed().as_millis() as u64,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accept_only_local_hosts_and_unicast_direct_routes() {
        for value in ["192.168.9.4", "10.7.5.2", "Studio-Mac.local", "mac.LOCAL"] {
            assert!(host(value), "{value}")
        }
        for value in [
            "",
            "localhost",
            "local",
            "example.com",
            "127.0.0.1",
            "169.254.169.254",
            "8.8.8.8",
            "100.64.0.1",
            "::1",
            "fc00::23",
            "::ffff:10.1.1.1",
            "me@mac.local",
            "a.local.evil",
            "a.b.local",
            "bad\\path.local",
            "abc.local:22",
            "foo.local\n",
            "-bad.local",
            "https://mac.local",
        ] {
            assert!(!host(value), "{value}")
        }
        let src = Ipv4Addr::new(192, 168, 2, 70);
        for dst in [
            "192.168.2.0",
            "192.168.2.255",
            "192.168.2.70",
            "192.168.3.2",
            "127.0.0.1",
            "1.1.1.1",
        ] {
            assert!(!same_network(dst.parse().unwrap(), src, 24));
        }
        assert!(same_network("192.168.2.10".parse().unwrap(), src, 24));
        assert!(!same_network("192.168.2.10".parse().unwrap(), src, 0));
    }
    #[test]
    #[ignore = "Route-only verification for the active PC, no connection or DNS"]
    fn check_chosen_route() {
        let dest = std::env::var("DENDRO_ROUTE_TEST").unwrap().parse().unwrap();
        assert_eq!(
            source_for(dest).unwrap().to_string(),
            std::env::var("DENDRO_SOURCE_TEST").unwrap()
        );
    }
}
