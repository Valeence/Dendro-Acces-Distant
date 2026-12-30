//! Read a single-peer client profile locally. No commands, hooks, Windows
//! routes or DNS settings are ever executed or installed.
use super::{private, Engine, Profile, Result, Zeroizing, STANDARD};
use serde::Serialize;
use std::{io::Read, net::IpAddr, path::Path, str::FromStr};

#[derive(Serialize, Clone)]
pub(crate) struct Fields {
    address: String,
    endpoint: String,
    peer: String,
    target: Option<String>,
}
pub(super) struct Import {
    pub(super) fields: Fields,
    networks: Vec<(IpAddr, u8)>,
    key: Zeroizing<String>,
    psk: Zeroizing<String>,
}
fn prefix(s: &str) -> Result<(IpAddr, u8)> {
    let (a, b) = s.trim().split_once('/').unwrap_or((s.trim(), ""));
    let ip = IpAddr::from_str(a).map_err(|_| "config")?;
    let max = if ip.is_ipv4() { 32 } else { 128 };
    let size = if b.is_empty() {
        max
    } else {
        b.parse().map_err(|_| "config")?
    };
    if size > max {
        return Err("config");
    }
    Ok((ip, size))
}
fn within(ip: IpAddr, (net, bits): (IpAddr, u8)) -> bool {
    match (ip, net) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            (u32::from(a) ^ u32::from(b)).leading_zeros() >= u32::from(bits)
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => {
            (u128::from(a) ^ u128::from(b)).leading_zeros() >= u32::from(bits)
        }
        _ => false,
    }
}
impl Import {
    pub(super) fn secrets(&self, p: &Profile) -> Result<(&str, &str)> {
        let target = p.target.parse::<IpAddr>().map_err(|_| "address")?;
        if p.peer != self.fields.peer
            || p.endpoint != self.fields.endpoint
            || p.address != self.fields.address
        {
            return Err("config");
        }
        if !self.networks.iter().any(|net| within(target, *net)) {
            return Err("route");
        }
        Ok((&self.psk, &self.key))
    }
}
pub(super) fn read(path: &Path) -> Result<Import> {
    if !path.is_absolute()
        || path.to_string_lossy().starts_with(r"\\")
        || !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() <= 65_536)
    {
        return Err("config");
    }
    let mut raw = Zeroizing::new(String::new());
    std::fs::File::open(path)
        .map_err(|_| "config")?
        .take(65_537)
        .read_to_string(&mut raw)
        .map_err(|_| "config")?;
    if raw.len() > 65536 {
        return Err("config");
    }
    parse(&raw)
}
pub(super) fn parse(raw: &str) -> Result<Import> {
    let mut section = "";
    let mut key = None;
    let mut psk = None;
    let mut peer = None;
    let mut addresses = Vec::new();
    let mut networks = Vec::new();
    let mut endpoint = None;
    for line in raw.trim_start_matches('\u{feff}').lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            section = match (section, line) {
                ("", "[Interface]") => "local",
                ("local", "[Peer]") => "remote",
                _ => return Err("config"),
            };
            continue;
        }
        let (k, v) = line.split_once('=').ok_or("config")?;
        let v = v.trim();
        match (section, k.trim()) {
            ("local", "Address") => {
                for a in v.split(',') {
                    addresses.push(prefix(a)?.0)
                }
            }
            ("local", "PrivateKey") if key.is_none() => key = Some(v),
            ("remote", "PublicKey") if peer.is_none() => peer = Some(v),
            ("remote", "PresharedKey") if psk.is_none() => psk = Some(v),
            ("remote", "Endpoint") if endpoint.is_none() => endpoint = Some(v),
            ("remote", "AllowedIPs") => {
                for a in v.split(',') {
                    networks.push(prefix(a)?)
                }
            }
            ("local", "DNS" | "MTU" | "ListenPort" | "Table" | "SaveConfig" | "FwMark")
            | ("remote", "PersistentKeepalive") => {}
            _ => return Err("config"),
        }
    }
    let check = |value: &str| {
        let decoded = Zeroizing::new(STANDARD.decode(value).unwrap_or_default());
        decoded.len() == 32 && decoded.iter().any(|v| *v != 0)
    };
    let key = key.filter(|v| check(v)).ok_or("config")?;
    let peer = peer.filter(|v| check(v)).ok_or("config")?;
    let endpoint = endpoint
        .filter(|x| x.len() < 265 && !x.is_empty())
        .ok_or("config")?;
    if networks.is_empty() || psk.is_some_and(|s| !check(s)) {
        return Err("config");
    }
    let address = addresses
        .into_iter()
        .filter(|a| private(*a) && networks.iter().any(|(net, _)| net.is_ipv4() == a.is_ipv4()))
        .min_by_key(|a| a.is_ipv6())
        .ok_or("config")?;
    // A single host in AllowedIPs can prefill the Mac. Never guess a host in a subnet.
    let target = match networks.as_slice() {
        [(host, bits)]
            if private(*host)
                && host != &address
                && *bits == if host.is_ipv4() { 32 } else { 128 } =>
        {
            Some(host.to_string())
        }
        _ => None,
    };
    Ok(Import {
        fields: Fields {
            address: address.to_string(),
            endpoint: endpoint.into(),
            peer: peer.into(),
            target,
        },
        networks,
        key: Zeroizing::new(key.into()),
        psk: Zeroizing::new(psk.unwrap_or("").into()),
    })
}
#[test]
fn import_is_scoped_and_never_serializes_secrets() {
    let private = STANDARD.encode([3u8; 32]);
    let public = STANDARD.encode([4u8; 32]);
    let psk = STANDARD.encode([5u8; 32]);
    let file=format!("[Interface]\nAddress = 10.1.0.2/32, fd00::4/128\nPrivateKey = {private}\nDNS = 8.8.8.8\n[Peer]\nPublicKey = {public}\nEndpoint = example.org:4123\nAllowedIPs = 10.1.0.0/24, ::/0\nPresharedKey = {psk}");
    let conf = parse(&file).unwrap();
    let json = serde_json::to_string(&conf.fields).unwrap();
    assert!(json.contains(&public) && !json.contains(&private) && !json.contains(&psk));
    let mut p = Profile {
        mode: super::Mode::Wireguard,
        endpoint: "example.org:4123".into(),
        address: "10.1.0.2".into(),
        peer: public,
        target: "10.1.0.1".into(),
        user: "example".into(),
        port: 22,
    };
    assert_eq!(conf.secrets(&p).unwrap(), (psk.as_str(), private.as_str()));
    p.target = "10.1.1.1".into();
    assert_eq!(conf.secrets(&p), Err("route"));
    assert!(parse(&(file.clone() + "\n[Peer]")).is_err());
    assert!(parse(&file.replace("DNS =", "PostUp =")).is_err());
}
