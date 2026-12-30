//! Pull-only development mode for one paired Mac. Paths and credentials never
//! come from the webview. A snapshot is inert until its digest is approved.
mod project;
mod runner;
use super::{locked, quick, root, Mode, Profile, Remote, Session};
use crate::modules::{ensure, read_limited, write_atomic};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager};

type Outcome<T> = Result<T, String>;
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const PROJECT: &str = "~/Developer/Dendro-App";
const DISABLED: &str = "Le mode développeur est réservé au Mac associé à ce PC en SSH local.";
const BUSY: &str = "Attends la fin de l’opération en cours.";
const LOCAL: &str = "Dossier de développement indisponible sur ce PC.";
const STALE: &str = "La sélection a changé. Vérifie la liste des fichiers puis réessaie.";
const SOURCE: &str = "Récupère de nouveau les sources depuis le Mac.";

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    device: String,
    tools: PathBuf,
    rust: PathBuf,
    reference: PathBuf,
    sign_tool: PathBuf,
    enabled: bool,
}

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn device(pin: &str, user: &str) -> String {
    sha(format!("{pin}\n{user}").as_bytes())
}
fn directory(root: &Path) -> PathBuf {
    root.join("developer")
}
fn read_json<T: serde::de::DeserializeOwned>(p: &Path, bound: u64) -> Outcome<T> {
    let b = read_limited(p, bound).map_err(|_| LOCAL)?;
    serde_json::from_slice(&b).map_err(|_| LOCAL.into())
}
fn write_json(p: &Path, v: &impl Serialize) -> Outcome<()> {
    let b = serde_json::to_vec(v).map_err(|_| LOCAL)?;
    write_atomic(p, &b).map_err(|_| LOCAL.into())
}
fn config(base: &Path, mac: &Session) -> Outcome<Config> {
    if mac.profile.mode != Mode::Local {
        return Err(DISABLED.into());
    }
    let cfg: Config =
        read_json(&directory(base).join("settings.json"), 16 * 1024).map_err(|_| DISABLED)?;
    if !cfg.enabled
        || cfg.device != device(&mac.fingerprint, &mac.profile.user)
        || quick::pin(base, &mac.profile)? != mac.fingerprint
        || !quick::ready(base, &mac.profile)
        || Profile::load(base, Mode::Local)?.as_ref() != Some(&mac.profile)
    {
        return Err(DISABLED.into());
    }
    Ok(cfg)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DevStatus {
    enabled: bool,
    phase: &'static str,
    step: &'static str,
    version: &'static str,
    source_version: Option<String>,
    next_version: Option<String>,
    rollback_version: Option<String>,
    digest: Option<String>,
    files: usize,
    changes: Vec<String>,
    error: Option<String>,
    log: Vec<String>,
    project: &'static str,
}
impl Default for DevStatus {
    fn default() -> Self {
        Self {
            enabled: false,
            phase: "idle",
            step: "",
            version: CURRENT,
            source_version: None,
            next_version: None,
            rollback_version: None,
            digest: None,
            files: 0,
            changes: vec![],
            error: None,
            log: vec![],
            project: PROJECT,
        }
    }
}
impl DevStatus {
    fn working(&self) -> bool {
        matches!(self.phase, "building" | "installing" | "fetching")
    }
    fn note(&mut self, step: &'static str, msg: &str) {
        self.step = step;
        if self.log.len() >= 60 {
            self.log.remove(0);
        }
        self.log.push(msg.into());
    }
}

#[derive(Default)]
struct Job {
    cancel: tokio_util::sync::CancellationToken,
    status: DevStatus,
    source: Option<Arc<project::Snapshot>>,
    device: String,
}
impl Job {
    fn bind(&mut self, dir: &Path, cfg: &Config) -> Outcome<()> {
        if self.device != cfg.device {
            if self.status.working() {
                return Err(BUSY.into());
            }
            *self = Self {
                device: cfg.device.clone(),
                ..Self::default()
            };
        }
        self.status.enabled = true;
        self.status.rollback_version = project::previous(dir, CURRENT);
        Ok(())
    }
    fn available(&self) -> Outcome<()> {
        if self.status.working() {
            return Err(BUSY.into());
        }
        Ok(())
    }
    fn approval(&self, digest: &str) -> Outcome<Arc<project::Snapshot>> {
        let snap = self.source.clone().ok_or(SOURCE)?;
        if self.status.digest.as_deref() != Some(digest) || snap.digest != digest {
            return Err(STALE.into());
        }
        Ok(snap)
    }
    fn failed(&mut self, error: String) {
        self.status.phase = "failed";
        self.status.error = Some(error);
    }
}
#[derive(Default)]
pub(super) struct Development {
    job: Arc<Mutex<Job>>,
    resume: tokio::sync::Mutex<bool>,
}
impl Development {
    pub(super) fn busy(&self) -> bool {
        matches!(locked(&self.job).status.phase, "building" | "fetching")
    }
}
pub(crate) fn installing(app: &AppHandle) -> bool {
    app.try_state::<Remote>()
        .is_some_and(|s| locked(&s.developer.job).status.phase == "installing")
}

#[tauri::command]
pub(crate) async fn remote_dev_status(app: AppHandle, id: u64) -> Outcome<DevStatus> {
    let state = app.state::<Remote>();
    let mac = state.current(id)?;
    let base = root(&app);
    let Ok(cfg) = config(&base, &mac) else {
        return Ok(DevStatus::default());
    };
    let mut job = locked(&state.developer.job);
    job.bind(&directory(&base), &cfg)?;
    Ok(job.status.clone())
}

fn allow_action(app: &AppHandle, id: u64) -> Outcome<(PathBuf, Config, Arc<Session>)> {
    let state = app.state::<Remote>();
    let mac = state.current(id)?;
    let base = root(app);
    let cfg = config(&base, &mac)?;
    let dir = directory(&base);
    ensure(&dir).map_err(|_| LOCAL)?;
    if crate::desktop::updating(app) || state.transferring() {
        return Err(BUSY.into());
    }
    Ok((dir, cfg, mac))
}

#[tauri::command]
pub(crate) async fn remote_dev_fetch(app: AppHandle, id: u64) -> Outcome<DevStatus> {
    let (dir, cfg, _) = allow_action(&app, id)?;
    let state = app.state::<Remote>();
    let slot = state.developer.job.clone();
    {
        let mut job = locked(&slot);
        job.available()?;
        job.bind(&dir, &cfg)?;
        job.source = None;
        job.status = DevStatus {
            enabled: true,
            phase: "fetching",
            rollback_version: job.status.rollback_version.clone(),
            ..Default::default()
        };
        job.status
            .note("receive", "Récupération du projet Mac par SSH local…");
    }
    crate::desktop::transfer_activity(&app);
    let receive = async {
        let temp = tempfile::Builder::new()
            .prefix("inbox-")
            .tempdir_in(&dir)
            .map_err(|_| LOCAL)?;
        super::dev_source::receive(&app, id, temp.path()).await?;
        tokio::task::spawn_blocking(move || project::inspect(temp, &dir, CURRENT))
            .await
            .map_err(|_| SOURCE)?
    }
    .await;
    let result = {
        let mut job = locked(&slot);
        match receive {
            Ok((snapshot, changes)) => {
                let view = &mut job.status;
                view.phase = "fetched";
                view.files = snapshot.files.len();
                view.changes = changes;
                view.digest = Some(snapshot.digest.clone());
                view.source_version = Some(snapshot.version.clone());
                view.next_version = Some(snapshot.next.clone());
                view.note(
                    "",
                    "Fichiers reçus. Vérifie les changements avant de compiler.",
                );
                job.source = Some(Arc::new(snapshot));
            }
            Err(error) => job.failed(error),
        }
        job.status.clone()
    };
    crate::desktop::transfer_activity(&app);
    Ok(result)
}

#[tauri::command]
pub(crate) async fn remote_dev_build(
    app: AppHandle,
    id: u64,
    digest: String,
) -> Outcome<DevStatus> {
    let (dir, cfg, _) = allow_action(&app, id)?;
    let state = app.state::<Remote>();
    let slot = state.developer.job.clone();
    let (snapshot, cancel) = {
        let mut job = locked(&slot);
        job.available()?;
        job.bind(&dir, &cfg)?;
        if !matches!(job.status.phase, "fetched" | "failed") {
            return Err(SOURCE.into());
        }
        let source = job.approval(&digest)?;
        job.cancel = tokio_util::sync::CancellationToken::new();
        job.status.phase = "building";
        job.status.error = None;
        job.status.log.clear();
        job.status
            .note("prepare", "Vérification de la copie approuvée…");
        (source, job.cancel.clone())
    };
    crate::desktop::transfer_activity(&app);
    let progress = slot.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        runner::run(&dir, &cfg, &snapshot, CURRENT, &cancel, |step, msg| {
            locked(&progress).status.note(step, msg)
        })
    })
    .await
    .unwrap_or_else(|_| Err("Compilation interrompue.".into()));
    let result = {
        let mut job = locked(&slot);
        match outcome {
            Ok(()) => {
                job.status.phase = "ready";
                job.status
                    .note("ready", "Tests réussis. Paquet Windows signé et vérifié.");
            }
            Err(message) => job.failed(message),
        }
        job.status.clone()
    };
    crate::desktop::transfer_activity(&app);
    Ok(result)
}

#[tauri::command]
pub(crate) async fn remote_dev_cancel(app: AppHandle, id: u64) -> Outcome<()> {
    let state = app.state::<Remote>();
    let mac = state.current(id)?;
    let cfg = config(&root(&app), &mac)?;
    let job = locked(&state.developer.job);
    if job.device != cfg.device || job.status.phase != "building" {
        return Err(STALE.into());
    }
    job.cancel.cancel();
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Resume {
    device: String,
    version: String,
    time: u64,
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn resume_file(dir: &Path) -> PathBuf {
    dir.join("reconnect.json")
}

#[tauri::command]
pub(crate) async fn remote_dev_install(
    app: AppHandle,
    id: u64,
    digest: String,
    rollback: bool,
    reconnect: bool,
    version: String,
) -> Outcome<DevStatus> {
    let state = app.state::<Remote>();
    let _guard = state.gate.try_lock().map_err(|_| BUSY)?;
    let (dir, cfg, mac) = allow_action(&app, id)?;
    if locked(&mac.screen).is_some()
        || !crate::desktop::ready_for_development_install(&app)
        || crate::system::fullscreen_app_active().await
    {
        return Err(
            "Arrête le partage d’écran, la capture ou le plein écran avant de relancer Dendro."
                .into(),
        );
    }
    let slot = &state.developer.job;
    let (version, prior_phase) = {
        let mut job = locked(slot);
        job.available()?;
        job.bind(&dir, &cfg)?;
        let target = if rollback {
            job.status
                .rollback_version
                .clone()
                .ok_or("Aucune version précédente enregistrée.")?
        } else {
            if job.status.phase != "ready" {
                return Err(STALE.into());
            }
            job.approval(&digest)?.next.clone()
        };
        if target != version {
            return Err(STALE.into());
        }
        let phase = job.status.phase;
        job.status.phase = "installing";
        job.status.error = None;
        job.status.note(
            "install",
            "Sauvegarde des réglages et préparation de la relance…",
        );
        (version, phase)
    };
    let resume = resume_file(&dir);
    let result = async {
        let package = project::package(&dir, &version)?;
        if !rollback {
            // A valid earlier build is compulsory for every upgrade.
            let previous = project::package(&dir, CURRENT)?;
            tokio::task::spawn_blocking(move || {
                dendro_system::verify_development(&previous, CURRENT)
            })
            .await
            .map_err(|_| LOCAL)??;
        }
        if state.current(id).is_err()
            || locked(&mac.screen).is_some()
            || locked(&mac.transfer).is_some()
            || !crate::desktop::ready_for_development_install(&app)
        {
            return Err(BUSY.to_owned());
        }
        if reconnect && project::version(&version)? >= [1, 21, 0] {
            write_json(
                &resume,
                &Resume {
                    device: cfg.device,
                    version: version.clone(),
                    time: now(),
                },
            )?;
        } else if resume.exists() {
            fs::remove_file(&resume).map_err(|_| LOCAL)?;
        }
        let (reply, rx) = std::sync::mpsc::channel();
        crate::desktop::state(&app).send(dendro_system::embedded::Command::InstallDevelopment {
            package,
            version,
            rollback,
            reply,
        })?;
        tokio::task::spawn_blocking(move || rx.recv())
            .await
            .map_err(|_| LOCAL)?
            .map_err(|_| "Le moteur a été fermé avant la mise à jour.")?
    }
    .await;
    let mut job = locked(slot);
    if let Err(message) = result {
        let _ = fs::remove_file(&resume);
        job.status.phase = prior_phase;
        job.status.step = if prior_phase == "ready" { "ready" } else { "" };
        job.status.error = Some(message.clone());
        return Err(message);
    }
    Ok(job.status.clone())
}

#[tauri::command]
pub(crate) async fn remote_dev_resume(app: AppHandle) -> Outcome<Option<u64>> {
    if !std::env::args_os().nth(1).is_some_and(|f| f == "--update") {
        return Ok(None);
    }
    let state = app.state::<Remote>();
    let mut done = state.developer.resume.lock().await;
    if *done {
        return Ok(None);
    }
    *done = true;
    let base = root(&app);
    let dir = directory(&base);
    let path = resume_file(&dir);
    let Ok(ticket) = read_json::<Resume>(&path, 2048) else {
        return Ok(None);
    };
    if fs::remove_file(&path).is_err() || !ticket.valid(CURRENT, now()) || state.busy() {
        return Ok(None);
    }
    let Ok(cfg) = read_json::<Config>(&dir.join("settings.json"), 16 * 1024) else {
        return Ok(None);
    };
    if !cfg.enabled || cfg.device != ticket.device {
        return Ok(None);
    }
    let Some(profile) = Profile::load(&base, Mode::Local)? else {
        return Ok(None);
    };
    if device(&quick::pin(&base, &profile)?, &profile.user) != ticket.device {
        return Ok(None);
    }
    super::remote_quick(app.clone(), profile)
        .await
        .map(Some)
        .map_err(str::to_owned)
}
impl Resume {
    fn valid(&self, version: &str, time: u64) -> bool {
        self.version == version && time.checked_sub(self.time).is_some_and(|n| n < 180)
    }
}
#[cfg(test)]
mod tests;
