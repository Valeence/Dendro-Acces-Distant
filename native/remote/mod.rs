//! One SSH session, explicitly local or inside WireGuard. No fallback between modes.
//! The SSH password is never persisted.
mod config;
pub(crate) mod dev_source;
pub(crate) mod developer;
pub(crate) mod files;
mod local;
pub(crate) mod monitor;
pub(crate) mod power;
mod qr;
mod quick;
pub(crate) mod screen;
pub(crate) mod terminal;
mod tunnel;
use quick::Transport;
#[cfg(test)]
pub(crate) mod tests;

use crate::modules::{ensure, read_limited, write_atomic};
use base64::{engine::general_purpose::STANDARD, Engine};
use russh::{
    client,
    keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate},
    Disconnect,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tauri::{AppHandle, Manager};
use tokio::{
    sync::{Mutex as AsyncMutex, OnceCell},
    time::timeout,
};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, &'static str>;
type Ssh = client::Handle<Verifier>;
fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
fn root(app: &AppHandle) -> PathBuf {
    locked(&crate::desktop::state(app).store).base.clone()
}
fn storage(root: &Path) -> Result<PathBuf> {
    let dir = root.join("remote");
    ensure(root)
        .and_then(|_| ensure(&dir))
        .map_err(|_| "storage")?;
    Ok(dir)
}
fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || matches!(v.octets(), [100, 64..=127, _, _]),
        IpAddr::V6(v) => v.is_unique_local(),
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Mode {
    #[default]
    Wireguard,
    Local,
}
impl Mode {
    fn is_wireguard(&self) -> bool {
        *self == Self::Wireguard
    }
    fn file(self) -> &'static str {
        match self {
            Self::Wireguard => "profile.json",
            Self::Local => "local.json",
        }
    }
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Profile {
    // Older profiles have no mode. Their JSON, pins and key slots stay unchanged.
    #[serde(default, skip_serializing_if = "Mode::is_wireguard")]
    mode: Mode,
    endpoint: String,
    peer: String,
    address: String,
    target: String,
    port: u16,
    user: String,
}
impl Profile {
    fn validate(&self) -> Result<()> {
        if self.user.is_empty()
            || self.user.len() > 64
            || !self
                .user
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        {
            return Err("user");
        }
        if self.mode == Mode::Local {
            if !self.address.is_empty() || !self.peer.is_empty() || !self.endpoint.is_empty() {
                return Err("profile");
            }
            if self.port == 0 || !local::host(&self.target) {
                return Err("lan");
            }
            return Ok(());
        }
        let local: IpAddr = self.address.parse().map_err(|_| "address")?;
        let remote: IpAddr = self.target.parse().map_err(|_| "address")?;
        if !private(local)
            || !private(remote)
            || local == remote
            || local.is_ipv4() != remote.is_ipv4()
            || self.port == 0
        {
            return Err("address");
        }
        let (host, port) = self.endpoint.rsplit_once(':').ok_or("endpoint")?;
        if host.is_empty()
            || host.len() > 253
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))
            || port.parse::<u16>().unwrap_or(0) == 0
        {
            return Err("endpoint");
        }
        if self.peer.len() != 44
            || !STANDARD
                .decode(&self.peer)
                .is_ok_and(|v| v.len() == 32 && v.iter().any(|b| *b != 0))
        {
            return Err("peer");
        }
        Ok(())
    }
    fn pin_path(&self, root: &Path) -> PathBuf {
        let host = self
            .target
            .parse::<IpAddr>()
            .map(|ip| ip.to_string())
            .unwrap_or_default();
        let data = match self.mode {
            Mode::Local => format!("local|{}|{}", self.target.to_ascii_lowercase(), self.port),
            Mode::Wireguard => format!("{}|{}|{}", self.peer, host, self.port),
        };
        let hash = Sha256::digest(data.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        root.join("remote").join(format!("ssh-{hash}.pin"))
    }
    fn save(&self, root: &Path) -> Result<()> {
        self.validate()?;
        let dir = storage(root)?;
        write_atomic(
            &dir.join(self.mode.file()),
            &serde_json::to_vec_pretty(self).map_err(|_| "profile")?,
        )
        .map_err(|_| "storage")
    }
    fn load(root: &Path, mode: Mode) -> Result<Option<Self>> {
        let file = storage(root)?.join(mode.file());
        if !file.try_exists().map_err(|_| "storage")? {
            return Ok(None);
        }
        let value: Self =
            serde_json::from_slice(&read_limited(&file, 4096).map_err(|_| "storage")?)
                .map_err(|_| "profile")?;
        if value.mode != mode {
            return Err("profile");
        }
        value.validate()?;
        Ok(Some(value))
    }
}
#[derive(Serialize)]
pub(crate) struct Settings {
    mode: Mode,
    public: Option<String>,
    profile: Option<Profile>,
    online: Option<u64>,
    quick: bool,
    name: Option<String>,
}
fn host_name(root: &Path, p: &Profile) -> Option<String> {
    let bytes = read_limited(&p.pin_path(root).with_extension("name"), 384).ok()?;
    String::from_utf8(bytes)
        .ok()
        .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
}
#[derive(Serialize, Clone, Debug)]
pub(crate) struct Proof {
    fingerprint: String,
    algorithm: String,
    known: bool,
    millis: u64,
}

struct Verifier {
    profile: Profile,
    pin: PathBuf,
    linked: Option<String>,
    expected: Option<String>,
    report: Arc<Mutex<Option<Result<Proof>>>>,
    millis: u64,
}
impl Verifier {
    fn inspect(&self, presented: &PublicKeyOrCertificate) -> Result<Proof> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = presented else {
            return Err("host-key");
        };
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        let pinned = match read_limited(&self.pin, 128) {
            Ok(saved) if saved == fingerprint.as_bytes() => true,
            Ok(_) => return Err("changed"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => return Err("storage"),
        };
        if self
            .linked
            .as_ref()
            .is_some_and(|known| known != &fingerprint)
        {
            return Err("changed");
        }
        let open_ssh = russh::keys::check_known_hosts(&self.profile.target, self.profile.port, key)
            .map_err(|_| "changed")?;
        if self
            .expected
            .as_ref()
            .is_some_and(|expected| expected != &fingerprint)
        {
            return Err("changed");
        }
        Ok(Proof {
            fingerprint,
            algorithm: key.algorithm().to_string(),
            known: pinned || open_ssh || self.linked.is_some(),
            millis: self.millis,
        })
    }
}
impl client::Handler for Verifier {
    type Error = russh::Error;
    async fn check_server_key(
        &mut self,
        server: &PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        let result = self.inspect(server);
        // Probe stops at the host key. A second independent handshake must
        // present the exact fingerprint the user saw, before any credential.
        let accept = self.expected.is_some() && result.is_ok();
        *locked(&self.report) = Some(result);
        Ok(accept)
    }
}
enum Link {
    Wireguard(tunnel::Worker),
    Local(local::Direct),
}
impl Link {
    async fn stop(&self) {
        match self {
            Self::Wireguard(w) => w.stop().await,
            Self::Local(s) => s.close(),
        }
    }
    async fn finished(&self) {
        match self {
            Self::Wireguard(w) => w.finished().await,
            Self::Local(s) => s.close(),
        }
    }
    fn source(&self) -> Option<std::net::Ipv4Addr> {
        match self {
            Self::Local(s) => Some(s.source),
            Self::Wireguard(_) => None,
        }
    }
}
trait Stream: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> Stream for T {}
async fn handshake(
    root: &Path,
    p: &Profile,
    wire: &Transport,
    expected: Option<String>,
) -> Result<(Proof, Option<(Ssh, Link)>)> {
    storage(root)?;
    let linked = local::linked_pin(root, p)?;
    let (stream, worker, millis, guard): (Box<dyn Stream>, _, _, _) = match p.mode {
        Mode::Wireguard => {
            let (s, w, ms) = tunnel::connect(root, p, &wire.psk, &wire.imported).await?;
            let guard = w.guard();
            (Box::new(s), Link::Wireguard(w), ms, Some(guard))
        }
        Mode::Local => {
            if !wire.psk.is_empty() || !wire.imported.is_empty() {
                return Err("profile");
            }
            let (s, w, ms) = local::connect(p).await?;
            (Box::new(s), Link::Local(w), ms, None)
        }
    };
    let report = Arc::new(Mutex::new(None));
    let login = expected.is_some();
    let handler = Verifier {
        profile: p.clone(),
        pin: p.pin_path(root),
        linked,
        expected,
        report: report.clone(),
        millis,
    };
    let mut config = client::Config::default();
    config.keepalive_interval = Some(Duration::from_secs(10));
    config.keepalive_max = 3;
    config.max_channels = 16;
    let Ok(conn) = timeout(
        Duration::from_secs(12),
        client::connect_stream(Arc::new(config), stream, handler),
    )
    .await
    else {
        worker.stop().await;
        return Err("ssh-timeout");
    };
    if let Some(guard) = guard {
        guard.disarm();
    }
    // One worker at a time: two would share the same WireGuard identity.
    if conn.is_err() {
        worker.finished().await;
    }
    let proof = locked(&report).take().ok_or("ssh")??;
    Ok((
        proof,
        if login {
            Some((conn.map_err(|_| "ssh")?, worker))
        } else {
            None
        },
    ))
}

struct Session {
    _restart_guard: Option<dendro_system::suite::ActiveSession>,
    id: u64,
    profile: Profile,
    fingerprint: String,
    transport: Transport,
    ssh: Ssh,
    worker: Link,
    stop: CancellationToken,
    screen: Mutex<Option<Arc<screen::Cast>>>,
    shells: Mutex<HashMap<u64, Arc<terminal::Shell>>>,
    sftp: OnceCell<russh_sftp::client::SftpSession>,
    transfer: Mutex<Option<CancellationToken>>,
    monitor: AsyncMutex<Option<(std::time::Instant, monitor::Metrics)>>,
}
impl Session {
    fn new(
        (ssh, worker): (Ssh, Link),
        profile: Profile,
        fingerprint: String,
        transport: Transport,
    ) -> Self {
        Self {
            _restart_guard: None,
            id: crate::util::unique_stamp() + 1,
            profile,
            fingerprint,
            transport,
            ssh,
            worker,
            stop: CancellationToken::new(),
            screen: Mutex::new(None),
            shells: Default::default(),
            sftp: OnceCell::new(),
            transfer: Mutex::new(None),
            monitor: AsyncMutex::new(None),
        }
    }
    async fn end(&self) {
        self.stop.cancel();
        screen::stop(self, None).await;
        if let Some(token) = locked(&self.transfer).take() {
            token.cancel();
        }
        let _ = timeout(
            Duration::from_secs(2),
            self.ssh.disconnect(Disconnect::ByApplication, "", ""),
        )
        .await;
        self.worker.finished().await;
    }
}
#[derive(Default)]
pub(crate) struct Remote {
    developer: developer::Development,
    online: Mutex<Option<Arc<Session>>>,
    gate: AsyncMutex<()>,
    proof: Mutex<Option<(Profile, Proof, Transport)>>,
    imported: Mutex<Option<Arc<config::Import>>>,
    attempt: Mutex<CancellationToken>,
}
impl Remote {
    fn current(&self, id: u64) -> Result<Arc<Session>> {
        let guard = locked(&self.online);
        guard
            .as_ref()
            .filter(|s| s.id == id && !s.ssh.is_closed() && !s.stop.is_cancelled())
            .cloned()
            .ok_or("offline")
    }
    fn busy(&self) -> bool {
        locked(&self.online)
            .as_ref()
            .is_some_and(|s| !s.ssh.is_closed())
    }
    fn start(&self) -> Result<CancellationToken> {
        if self.busy() {
            return Err("connected");
        }
        let mut token = locked(&self.attempt);
        *token = CancellationToken::new();
        Ok(token.clone())
    }
    fn publish(&self, root: &Path, cancel: &CancellationToken, mut session: Session) -> Result<u64> {
        session._restart_guard = Some(dendro_system::suite::ActiveSession::enter().ok_or("busy")?);
        let mut slot = locked(&self.online);
        if cancel.is_cancelled() {
            return Err("cancelled");
        }
        let id = session.id;
        power::remember(root, &session);
        if let Some(old) = slot.replace(Arc::new(session)) {
            old.stop.cancel();
        }
        locked(&self.proof).take();
        locked(&self.imported).take();
        Ok(id)
    }
    pub(crate) fn transferring(&self) -> bool {
        self.developer.busy() || locked(&self.online)
            .as_ref()
            .is_some_and(|s| locked(&s.transfer).is_some())
    }
}
/// Before the process exits, so that no command goes on alone on the Mac and
/// an update can replace the worker. Cooling is already back to the motherboard.
pub(crate) fn leave(app: &AppHandle) {
    let state = app.state::<Remote>();
    locked(&state.attempt).cancel();
    let last = locked(&state.online).take();
    tauri::async_runtime::block_on(tunnel_end(last));
}
async fn tunnel_end(last: Option<Arc<Session>>) {
    let end = async {
        if let Some(last) = last {
            last.end().await;
        }
        tunnel::all_gone().await;
    };
    if timeout(Duration::from_millis(2500), end).await.is_err() {
        tunnel::kill_all().await;
    }
}
fn session(app: &AppHandle, id: u64) -> Result<Arc<Session>> {
    app.state::<Remote>().current(id)
}

#[tauri::command]
pub(crate) async fn remote_settings(
    app: AppHandle,
    create: bool,
    mode: Option<Mode>,
) -> Result<Settings> {
    let root = root(&app);
    {
        let state = app.state::<Remote>();
        let slot = locked(&state.online);
        if let Some(s) = slot
            .as_ref()
            .filter(|s| !s.ssh.is_closed() && !s.stop.is_cancelled())
        {
            if create {
                return Err("connected");
            }
            return Ok(Settings {
                mode: s.profile.mode,
                public: None,
                profile: Some(s.profile.clone()),
                online: Some(s.id),
                quick: quick::ready(&root, &s.profile),
                name: host_name(&root, &s.profile),
            });
        }
    }
    let mode = mode.unwrap_or_default();
    let mut profile = Profile::load(&root, mode)?;
    let public = match mode {
        Mode::Local => {
            if create {
                return Err("profile");
            }
            if profile.is_none() {
                profile = local::suggestion(&root)?.map(|(p, _)| p);
            }
            None
        }
        Mode::Wireguard => tunnel::public(&root, create).await?,
    };
    let quick = profile.as_ref().is_some_and(|p| quick::ready(&root, p));
    let name = profile.as_ref().and_then(|p| host_name(&root, p));
    Ok(Settings {
        mode,
        public,
        profile,
        online: None,
        quick,
        name,
    })
}
#[tauri::command]
pub(crate) async fn remote_import(app: AppHandle) -> Result<config::Fields> {
    let state = app.state::<Remote>();
    let _guard = state.gate.try_lock().map_err(|_| "busy")?;
    if state.busy() {
        return Err("connected");
    }
    let file = rfd::AsyncFileDialog::new()
        .set_title("WireGuard · Profil dédié au PC")
        .add_filter("WireGuard", &["conf"])
        .pick_file()
        .await
        .ok_or("cancelled")?;
    let path = file.path().to_path_buf();
    let item = tokio::task::spawn_blocking(move || config::read(&path))
        .await
        .map_err(|_| "config")??;
    let fields = item.fields.clone();
    locked(&state.proof).take();
    *locked(&state.imported) = Some(Arc::new(item));
    Ok(fields)
}
#[tauri::command]
pub(crate) async fn remote_qr(app: AppHandle, clipboard: bool) -> Result<config::Fields> {
    let state = app.state::<Remote>();
    let _guard = state.gate.try_lock().map_err(|_| "busy")?;
    if state.busy() {
        return Err("connected");
    }
    let path = if clipboard {
        None
    } else {
        let file = rfd::AsyncFileDialog::new()
            .set_title("WireGuard · QR code du PC")
            .add_filter("QR code", &["png", "jpeg", "jpg"])
            .pick_file()
            .await
            .ok_or("cancelled")?;
        Some(file.path().to_path_buf())
    };
    let item = tokio::task::spawn_blocking(move || qr::read(path))
        .await
        .map_err(|_| "qr")??;
    let fields = item.fields.clone();
    locked(&state.proof).take();
    *locked(&state.imported) = Some(Arc::new(item));
    Ok(fields)
}
#[tauri::command]
pub(crate) async fn remote_save(app: AppHandle, profile: Profile) -> Result<()> {
    let state = app.state::<Remote>();
    let _guard = state.gate.try_lock().map_err(|_| "busy")?;
    if state.busy() {
        return Err("connected");
    }
    profile.save(&root(&app))
}
#[tauri::command]
pub(crate) async fn remote_probe(
    app: AppHandle,
    profile: Profile,
    psk: String,
    imported: bool,
) -> Result<Proof> {
    let psk = Zeroizing::new(psk);
    let state = app.state::<Remote>();
    let _guard = state.gate.try_lock().map_err(|_| "busy")?;
    let cancel = state.start()?;
    locked(&state.proof).take();
    let root = root(&app);
    profile.validate()?;
    let wire = if profile.mode == Mode::Local {
        locked(&state.imported).take();
        if imported || !psk.is_empty() {
            return Err("profile");
        }
        Transport::default()
    } else if imported {
        let item = locked(&state.imported).clone().ok_or("config")?;
        let (shared, private) = item.secrets(&profile)?;
        Transport::new(shared, private)
    } else {
        locked(&state.imported).take();
        let mut wire = Transport::new(&psk, "");
        // A saved QR client can outlive a DHCP change. Slot binds it to the
        // original peer, addresses, SSH host, port and account. A damaged
        // credential must not block password login via the normal PC key.
        if psk.is_empty() {
            if let Ok(fp) = quick::pin(&root, &profile) {
                if let Ok(Some(key)) = quick::Slot::new(&root, &profile, &fp)?.read() {
                    if key.active {
                        wire = key.transport;
                    }
                }
            }
        }
        wire
    };
    let (proof, _) = tokio::select! {
        res=handshake(&root,&profile,&wire,None)=>res?,
        _=cancel.cancelled()=>return Err("cancelled"),
    };
    let mut slot = locked(&state.proof);
    if cancel.is_cancelled() {
        return Err("cancelled");
    }
    *slot = Some((profile, proof.clone(), wire));
    Ok(proof)
}
async fn authenticate(
    ssh: &mut Ssh,
    user: &str,
    secret: Zeroizing<String>,
    use_key: bool,
) -> Result<()> {
    let result = if use_key {
        let file = rfd::AsyncFileDialog::new()
            .set_title("Clé privée SSH · OpenSSH")
            .pick_file()
            .await
            .ok_or("cancelled")?;
        let path = file.path().to_path_buf();
        let key = tokio::task::spawn_blocking(move || {
            if !std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() < 1_048_576) {
                return Err("key");
            }
            russh::keys::load_secret_key(&path, (!secret.is_empty()).then_some(secret.as_str()))
                .map_err(|_| "key")
        })
        .await
        .map_err(|_| "key")??;
        let hash = if key.algorithm().is_rsa() {
            ssh.best_supported_rsa_hash()
                .await
                .map_err(|_| "key")?
                .flatten()
        } else {
            None
        };
        timeout(
            Duration::from_secs(16),
            ssh.authenticate_publickey(user, PrivateKeyWithHashAlg::new(Arc::new(key), hash)),
        )
        .await
    } else {
        if secret.is_empty() || secret.len() > 4096 {
            return Err("secret");
        }
        timeout(
            Duration::from_secs(16),
            ssh.authenticate_password(user, secret.as_str()),
        )
        .await
    };
    if result
        .map_err(|_| "ssh-timeout")?
        .map_err(|_| "ssh")?
        .success()
    {
        Ok(())
    } else {
        Err("login")
    }
}
#[tauri::command]
pub(crate) async fn remote_connect(
    app: AppHandle,
    fingerprint: String,
    mode: Mode,
    approved: bool,
    secret: String,
    use_key: bool,
) -> Result<u64> {
    let secret = Zeroizing::new(secret);
    let _connecting = dendro_system::suite::ActiveSession::enter().ok_or("busy")?;
    let state = app.state::<Remote>();
    let _guard = state.gate.try_lock().map_err(|_| "busy")?;
    let cancel = state.start()?;
    let (profile, proof, wire) = locked(&state.proof).clone().ok_or("proof")?;
    if profile.mode != mode || proof.fingerprint != fingerprint || (!proof.known && !approved) {
        return Err("proof");
    }
    let root = root(&app);
    let login = async {
        let (fresh, client) = handshake(&root, &profile, &wire, Some(fingerprint.clone())).await?;
        if !fresh.known && !approved {
            return Err("proof");
        }
        let mut client = client.ok_or("ssh")?;
        authenticate(&mut client.0, &profile.user, secret, use_key).await?;
        storage(&root)?;
        write_atomic(&profile.pin_path(&root), fresh.fingerprint.as_bytes())
            .map_err(|_| "storage")?;
        if wire.imported.is_empty() {
            profile.save(&root)?;
        }
        Ok::<_, &'static str>(client)
    };
    let client = tokio::select! {
        res=login=>res?,
        _=cancel.cancelled()=>return Err("cancelled"),
    };
    state.publish(&root, &cancel, Session::new(client, profile, fingerprint, wire))
}

async fn quick_login(root: &Path, profile: &Profile) -> Result<Session> {
    if Profile::load(root, profile.mode)?.as_ref() != Some(profile) {
        return Err("unpaired");
    }
    let fp = quick::pin(root, profile)?;
    let key = quick::Slot::new(root, profile, &fp)?
        .read()?
        .filter(|k| k.active)
        .ok_or("unpaired")?;
    let signing = key.signing_key();
    let (proof, client) = handshake(root, profile, &key.transport, Some(fp.clone())).await?;
    if !proof.known {
        return Err("changed");
    }
    let (mut ssh, worker) = client.ok_or("ssh")?;
    if worker.source() != key.source {
        return Err("source");
    }
    let auth = ssh.authenticate_publickey(
        &profile.user,
        PrivateKeyWithHashAlg::new(Arc::new(signing), None),
    );
    if !timeout(Duration::from_secs(16), auth)
        .await
        .map_err(|_| "ssh-timeout")?
        .map_err(|_| "ssh")?
        .success()
    {
        return Err("denied");
    }
    Ok(Session::new(
        (ssh, worker),
        profile.clone(),
        fp,
        key.transport,
    ))
}
#[tauri::command]
pub(crate) async fn remote_quick(app: AppHandle, profile: Profile) -> Result<u64> {
    let _connecting = dendro_system::suite::ActiveSession::enter().ok_or("busy")?;
    let state = app.state::<Remote>();
    let _guard = state.gate.try_lock().map_err(|_| "busy")?;
    let cancel = state.start()?;
    let root = root(&app);
    let connected = tokio::select! {
        res=quick_login(&root,&profile)=>res?,
        _=cancel.cancelled()=>return Err("cancelled"),
    };
    state.publish(&root, &cancel, connected)
}
#[tauri::command]
pub(crate) async fn remote_pair(app: AppHandle, id: u64, enabled: bool) -> Result<()> {
    let state = app.state::<Remote>();
    let _guard = state.gate.try_lock().map_err(|_| "busy")?;
    let active = state.current(id)?;
    if locked(&active.transfer).is_some() {
        return Err("busy");
    }
    if !enabled {
        screen::stop(&active, None).await;
    }
    quick::configure(&root(&app), &active, enabled).await
}
#[tauri::command]
pub(crate) async fn remote_disconnect(app: AppHandle) -> Result<()> {
    let state = app.state::<Remote>();
    locked(&state.attempt).cancel();
    locked(&state.proof).take();
    locked(&state.imported).take();
    let previous = locked(&state.online).take();
    if let Some(old) = previous {
        old.end().await;
    }
    Ok(())
}
#[tauri::command]
pub(crate) fn remote_state(app: AppHandle) -> Option<u64> {
    let state = app.state::<Remote>();
    let mut slot = locked(&state.online);
    if slot.as_ref().is_some_and(|s| s.ssh.is_closed()) {
        if let Some(s) = slot.take() {
            s.stop.cancel();
        }
    }
    slot.as_ref().map(|s| s.id)
}
