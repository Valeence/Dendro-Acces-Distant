//! One credential per authenticated Mac, account and connection mode. Neither a
//! password nor a private key is returned to the webview. A changed SSH host
//! key or an edited profile cannot unlock a credential for another machine.
use super::{
    read_limited, storage, timeout, write_atomic, Duration, Mode, Profile, Result, Session,
    Zeroizing,
};
use rand_core::{OsRng, RngCore};
use russh::{
    keys::{ssh_key::private::Ed25519Keypair, PrivateKey},
    ChannelMsg,
};
use sha2::{Digest, Sha256};
use std::{
    net::{IpAddr, Ipv4Addr},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    },
};
use zeroize::Zeroize;

#[derive(Default, Clone)]
pub(super) struct Transport {
    pub(super) psk: Zeroizing<String>,
    pub(super) imported: Zeroizing<String>,
}
impl Transport {
    pub(super) fn new(psk: &str, imported: &str) -> Self {
        Self {
            psk: Zeroizing::new(psk.into()),
            imported: Zeroizing::new(imported.into()),
        }
    }
}
pub(super) struct Credential {
    seed: Zeroizing<[u8; 32]>,
    pub(super) transport: Transport,
    pub(super) active: bool,
    pub(super) source: Option<Ipv4Addr>,
}
impl Credential {
    fn generate(transport: Transport) -> Result<Self> {
        let mut seed = Zeroizing::new([0; 32]);
        OsRng.try_fill_bytes(&mut *seed).map_err(|_| "vault")?;
        Ok(Self {
            seed,
            transport,
            active: false,
            source: None,
        })
    }
    pub(super) fn signing_key(&self) -> PrivateKey {
        Ed25519Keypair::from_seed(&self.seed).into()
    }
    /// Proof for the fixed, domain-separated local display protocol. The
    /// challenge is read from the pinned SSH channel, never from the webview.
    pub(super) fn screen_proof(
        &self,
        profile: super::screen::Profile,
        access: super::screen::Access,
        viewport: Option<super::screen::Viewport>,
        display: u32,
        challenge: &[u8],
    ) -> Result<Vec<u8>> {
        use ed25519_dalek::{Signer, SigningKey};
        let ip = self.source.filter(|ip| ip.is_private()).ok_or("unpaired")?;
        let profile = profile.wire(access, viewport)?;
        let access = access.as_str();
        if !self.active || challenge.len() != 32 {
            return Err("unpaired");
        }
        let mut message =
            format!("Dendro local display v1\n{profile}\n{ip}\n{access}\n{display}\n").into_bytes();
        message.extend_from_slice(challenge);
        let key = SigningKey::from_bytes(&self.seed);
        let mut proof = key.verifying_key().to_bytes().to_vec();
        proof.extend_from_slice(&key.sign(&message).to_bytes());
        Ok(proof)
    }
    fn encode(&self) -> Result<Zeroizing<Vec<u8>>> {
        let mut buf = Zeroizing::new(Vec::with_capacity(124));
        // Keep v1 for existing WireGuard credentials. v2 records the LAN
        // source address so revocation still works after a DHCP change.
        if self.source.is_some()
            && (!self.transport.psk.is_empty() || !self.transport.imported.is_empty())
        {
            return Err("vault");
        }
        buf.extend_from_slice(&[if self.source.is_some() { 2 } else { 1 }, self.active as u8]);
        buf.extend_from_slice(&*self.seed);
        for item in [&self.transport.psk, &self.transport.imported] {
            if !matches!(item.len(), 0 | 44) {
                return Err("vault");
            }
            buf.push(item.len() as u8);
            buf.extend_from_slice(item.as_bytes());
        }
        if let Some(ip) = self.source {
            buf.extend_from_slice(&ip.octets());
        }
        Ok(buf)
    }
    fn decode(b: &[u8]) -> Result<Self> {
        if b.len() < 36 || !matches!(b[0], 1 | 2) || b[1] > 1 {
            return Err("vault");
        }
        let mut seed = Zeroizing::new([0; 32]);
        seed.copy_from_slice(&b[2..34]);
        let mut rest = &b[34..];
        let mut item = || -> Result<&str> {
            let (&n, bytes) = rest.split_first().ok_or("vault")?;
            if !matches!(n, 0 | 44) || bytes.len() < n as usize {
                return Err("vault");
            }
            let (field, next) = bytes.split_at(n as usize);
            rest = next;
            std::str::from_utf8(field).map_err(|_| "vault")
        };
        let transport = Transport::new(item()?, item()?);
        let source = match (b[0], rest) {
            (1, []) => None,
            (2, [a, b, c, d]) if transport.psk.is_empty() && transport.imported.is_empty() => {
                let ip = Ipv4Addr::new(*a, *b, *c, *d);
                if !ip.is_private() {
                    return Err("vault");
                }
                Some(ip)
            }
            _ => return Err("vault"),
        };
        Ok(Self {
            seed,
            transport,
            source,
            active: b[1] != 0,
        })
    }
}

fn dpapi(input: &[u8], entropy: &[u8], protect: bool) -> Result<Zeroizing<Vec<u8>>> {
    fn blob(bytes: &[u8]) -> Result<CRYPT_INTEGER_BLOB> {
        Ok(CRYPT_INTEGER_BLOB {
            cbData: bytes.len().try_into().map_err(|_| "vault")?,
            pbData: bytes.as_ptr().cast_mut(),
        })
    }
    let data = blob(input)?;
    let scope = blob(entropy)?;
    let mut out = CRYPT_INTEGER_BLOB::default();
    // DPAPI reads both buffers synchronously, allocates its result via LocalAlloc
    // and uses the signed-in user. No machine-wide or interactive fallback.
    unsafe {
        let ok = if protect {
            CryptProtectData(
                &data,
                null(),
                &scope,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &data,
                null_mut(),
                &scope,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 || out.pbData.is_null() {
            return Err("vault");
        }
        let slice = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let result = Zeroizing::new(slice.to_vec());
        slice.zeroize();
        LocalFree(out.pbData.cast());
        Ok(result)
    }
}

pub(super) fn pin(root: &Path, p: &Profile) -> Result<String> {
    let bytes = read_limited(&p.pin_path(root), 128).map_err(|_| "unpaired")?;
    let value = String::from_utf8(bytes).map_err(|_| "changed")?;
    if !value.starts_with("SHA256:") || value.len() != 50 {
        return Err("changed");
    }
    Ok(value)
}

pub(super) struct Slot {
    file: PathBuf,
    entropy: [u8; 32],
}
impl Slot {
    pub(super) fn new(root: &Path, p: &Profile, fingerprint: &str) -> Result<Self> {
        p.validate()?;
        // Endpoint can change with DHCP. The WireGuard peer and SSH host must not.
        let scope = match p.mode {
            Mode::Local => format!(
                "Dendro-SSH-local-v1|{}|{}|{}|{}",
                p.target.to_ascii_lowercase(),
                p.port,
                p.user,
                fingerprint
            ),
            Mode::Wireguard => format!(
                "Dendro-SSH-v1|{}|{}|{}|{}|{}|{}",
                p.peer, p.address, p.target, p.port, p.user, fingerprint
            ),
        };
        let entropy: [u8; 32] = Sha256::digest(scope.as_bytes()).into();
        let name = entropy
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        Ok(Self {
            file: storage(root)?.join(format!("quick-{name}.dpapi")),
            entropy,
        })
    }
    pub(super) fn read(&self) -> Result<Option<Credential>> {
        if !self.file.try_exists().map_err(|_| "vault")? {
            return Ok(None);
        }
        let cipher = read_limited(&self.file, 4096).map_err(|_| "vault")?;
        let clear = dpapi(&cipher, &self.entropy, false)?;
        Ok(Some(Credential::decode(&clear)?))
    }
    fn store(&self, key: &Credential) -> Result<()> {
        let bytes = dpapi(&key.encode()?, &self.entropy, true)?;
        write_atomic(&self.file, &bytes).map_err(|_| "vault")
    }
    fn remove(&self) -> Result<()> {
        std::fs::remove_file(&self.file).map_err(|_| "vault")
    }
}

pub(super) fn ready(root: &Path, p: &Profile) -> bool {
    pin(root, p)
        .and_then(|fp| Slot::new(root, p, &fp)?.read())
        .is_ok_and(|v| v.is_some_and(|k| k.active && (p.mode == Mode::Local) == k.source.is_some()))
}

fn script(p: &Profile, credential: &Credential, enable: bool) -> Result<String> {
    let address = match p.mode {
        Mode::Wireguard => p.address.parse::<IpAddr>().map_err(|_| "address")?,
        Mode::Local => IpAddr::V4(
            credential
                .source
                .filter(|ip| ip.is_private())
                .ok_or("lan")?,
        ),
    };
    let public = credential
        .signing_key()
        .public_key()
        .to_openssh()
        .map_err(|_| "key")?;
    // Only the canonical IP and this locally generated, comment-free key enter
    // the script. No user-provided filenames, account names or shell fragments.
    let encoded = public.trim().strip_prefix("ssh-ed25519 ").ok_or("key")?;
    if !encoded
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"+/=".contains(&c))
    {
        return Err("key");
    }
    let action = if enable { "add" } else { "remove" };
    let entry = format!("from=\"{address}\",restrict,pty ssh-ed25519 {encoded} Dendro-App");
    Ok(format!(
        "action={action}\nentry='{entry}'\n{}",
        include_str!("authorize.sh").replace("\r\n", "\n")
    ))
}

async fn update_mac(s: &Session, script: String) -> Result<()> {
    let mut channel = s.ssh.channel_open_session().await.map_err(|_| "pair")?;
    channel.exec(true, "/bin/sh -s").await.map_err(|_| "pair")?;
    super::terminal::accepted(&mut channel)
        .await
        .map_err(|_| "pair")?;
    channel.data_bytes(script).await.map_err(|_| "pair")?;
    channel.eof().await.map_err(|_| "pair")?;
    let mut status = None;
    let mut reply = Vec::new();
    while let Some(message) = channel.wait().await {
        match message {
            ChannelMsg::Data { data } => {
                if reply.len() + data.len() > 4096 {
                    return Err("pair");
                }
                reply.extend_from_slice(&data);
            }
            ChannelMsg::ExitStatus { exit_status } => status = Some(exit_status),
            ChannelMsg::Close => break,
            _ => {}
        }
    }
    if status == Some(0) && reply.ends_with(b"dendro-key-ok\n") {
        Ok(())
    } else {
        Err("pair")
    }
}

async fn confirm(s: &Session, script: String) -> Result<()> {
    tokio::select! {
        _=s.stop.cancelled()=>Err("offline"),
        status=timeout(Duration::from_secs(12),update_mac(s,script))=>status.map_err(|_|"pair")?,
    }
}

// Only called following a deliberate action in an authenticated session.
// Keeping an inactive key until the Mac acknowledges the update makes retries
// idempotent even if the SSH connection drops during authorization.
pub(super) async fn configure(root: &Path, s: &Session, enable: bool) -> Result<()> {
    let fp = pin(root, &s.profile)?;
    if fp != s.fingerprint {
        return Err("changed");
    }
    let slot = Slot::new(root, &s.profile, &fp)?;
    let mut key = match slot.read()? {
        Some(key) => key,
        None if enable => Credential::generate(s.transport.clone())?,
        None => return Ok(()),
    };
    if enable {
        // A user who explicitly reauthorizes this PC after its address
        // changed must not leave the old from= permission behind.
        if key.source != s.worker.source() {
            if key.source.is_some() {
                confirm(s, script(&s.profile, &key, false)?).await?;
            }
            key.active = false;
            key.source = s.worker.source();
        }
        key.transport = s.transport.clone();
        if !key.active {
            slot.store(&key)?;
        }
    }
    confirm(s, script(&s.profile, &key, enable)?).await?;
    if enable {
        key.active = true;
        slot.store(&key)?;
        s.profile.save(root)
    } else {
        slot.remove()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_lan_key_restricted_to_the_address_of_this_pc() {
        let tmp = tempfile::tempdir().unwrap();
        let vpn = super::super::tests::profile();
        let local = super::super::tests::lan_profile();
        let old = Slot::new(tmp.path(), &vpn, "same-mac").unwrap();
        let slot = Slot::new(tmp.path(), &local, "same-mac").unwrap();
        assert_ne!(old.file, slot.file);
        let mut key = Credential::generate(Transport::default()).unwrap();
        assert_eq!(key.encode().unwrap()[0], 1);
        assert!(Credential::decode(&key.encode().unwrap())
            .unwrap()
            .source
            .is_none());
        assert_eq!(script(&local, &key, true), Err("lan"));
        key.source = Some(Ipv4Addr::new(192, 168, 1, 7));
        key.active = true;
        slot.store(&key).unwrap();
        assert!(old.read().unwrap().is_none());
        let restored = slot.read().unwrap().unwrap();
        assert_eq!(restored.source, key.source);
        assert!(restored.active);
        for action in [true, false] {
            let code = script(&local, &restored, action).unwrap();
            assert!(code.contains(r#"from="192.168.1.7",restrict,pty ssh-ed25519 "#));
        }
        let mut bytes = restored.encode().unwrap();
        assert_eq!(bytes[0], 2);
        bytes.pop();
        assert!(Credential::decode(&bytes).is_err());
        key.transport = Transport::new(&"a".repeat(44), "");
        assert!(key.encode().is_err());
    }
    #[test]
    fn encrypted_secret_bound_to_account_tunnel_and_host() {
        let tmp = tempfile::tempdir().unwrap();
        let p = super::super::tests::profile();
        let slot = Slot::new(tmp.path(), &p, "host-1").unwrap();
        let transport = Transport::new(&"a".repeat(44), &"b".repeat(44));
        let key = Credential::generate(transport).unwrap();
        slot.store(&key).unwrap();
        let locked = std::fs::read(&slot.file).unwrap();
        assert!(!locked
            .windows(32)
            .any(|w| w == &*key.seed || w == [b'a'; 32] || w == [b'b'; 32]));
        let loaded = slot.read().unwrap().unwrap();
        assert!(!loaded.active);
        assert_eq!(
            key.signing_key().public_key(),
            loaded.signing_key().public_key()
        );
        assert_eq!(&*loaded.transport.psk, &"a".repeat(44));
        assert_eq!(&*loaded.transport.imported, &"b".repeat(44));
        let change = |q: &Profile, fp: &str| {
            let other = Slot::new(tmp.path(), q, fp).unwrap();
            assert_ne!(other.file, slot.file);
            std::fs::write(&other.file, &locked).unwrap();
            assert!(matches!(other.read(), Err("vault")));
        };
        change(&p, "host-2");
        let mut q = p.clone();
        q.user = "someone".into();
        change(&q, "host-1");
        q = p.clone();
        q.address = "10.217.5.3".into();
        change(&q, "host-1");
        q = p.clone();
        q.peer = super::super::tests::different_peer();
        change(&q, "host-1");
        q = p.clone();
        q.endpoint = "different.local:4242".into();
        assert_eq!(slot.file, Slot::new(tmp.path(), &q, "host-1").unwrap().file);
        let mut damaged = locked;
        damaged[20] ^= 1;
        std::fs::write(&slot.file, damaged).unwrap();
        assert!(matches!(slot.read(), Err("vault")));
    }
}
