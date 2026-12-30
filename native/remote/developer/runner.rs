use super::*;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tempfile::Builder;
use tokio_util::sync::CancellationToken;
use windows_sys::Win32::System::JobObjects::*;

const RUNNER: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../scripts/development/build.cjs"));
const CACHE: &str =
    "Espace de compilation indisponible. Ferme les autres compilations et vérifie le disque.";
const BUILD:&str="Échec de la compilation. Consulte developer\\build.log dans les données locales de Dendro App.";
const TOOL: &str = "Les outils de compilation de ce PC sont incomplets.";
const MARKER: &[u8] = b"Dendro App development cache 1\n";

/// Only preserve the two Cargo caches of the previous build. All sources,
/// JS dependencies and generated output must be fresh. An existing unmarked
/// directory is never overwritten or adopted.
fn prepare(dir: &Path) -> Outcome<PathBuf> {
    let work = dir.join("work");
    if work.try_exists().map_err(|_| CACHE)? {
        ensure(&work).map_err(|_| CACHE)?;
        if read_limited(&work.join(".dendro-cache"), 128).map_err(|_| CACHE)? != MARKER {
            return Err(CACHE.into());
        }
        let old = Builder::new()
            .prefix("retired-")
            .tempdir_in(dir)
            .map_err(|_| CACHE)?;
        let prior = old.path().join("work");
        fs::rename(&work, &prior).map_err(|_| CACHE)?;
        fs::create_dir(&work).map_err(|_| CACHE)?;
        fs::write(work.join(".dendro-cache"), MARKER).map_err(|_| CACHE)?;
        for relative in ["src-tauri/target", "system/Sources/Rust/target"] {
            let cache = prior.join(relative);
            if !cache.try_exists().map_err(|_| CACHE)? {
                continue;
            }
            let mut here = prior.clone();
            for component in Path::new(relative).components() {
                here.push(component);
                ensure(&here).map_err(|_| CACHE)?;
            }
            let dest = work.join(relative);
            fs::create_dir_all(dest.parent().ok_or(CACHE)?).map_err(|_| CACHE)?;
            fs::rename(cache, dest).map_err(|_| CACHE)?;
        }
    } else {
        fs::create_dir(&work).map_err(|_| CACHE)?;
        fs::write(work.join(".dendro-cache"), MARKER).map_err(|_| CACHE)?;
    }
    Ok(work)
}

fn publish(dir: &Path, work: &Path, source: &project::Snapshot, current: &str) -> Outcome<()> {
    let next = &source.next;
    let target = project::package(dir, next)?;
    if target.try_exists().map_err(|_| CACHE)? {
        return Err("Ce numéro est déjà utilisé. Récupère de nouveau le projet.".into());
    }
    let temp = Builder::new()
        .prefix("package-")
        .tempdir_in(dir)
        .map_err(|_| CACHE)?;
    let built = work.join("artifacts");
    ensure(&built).map_err(|_| BUILD)?;
    for (name, limit) in [
        (format!("Dendro-App-{next}-win-x64.zip"), 160 * 1024 * 1024),
        ("SHA256SUMS.txt".into(), 8192),
        ("SHA256SUMS.txt.sig".into(), 64),
    ] {
        let data = read_limited(&built.join(&name), limit).map_err(|_| BUILD)?;
        fs::write(temp.path().join(name), data).map_err(|_| CACHE)?;
    }
    dendro_system::verify_development(temp.path(), next)?;
    write_json(&temp.path().join("sources.json"), &source.files)?;
    write_json(&temp.path().join("previous.json"), &current)?;
    fs::rename(temp.path(), target).map_err(|_| CACHE)?;
    Ok(())
}

pub(super) fn run(
    dir: &Path,
    cfg: &Config,
    source: &project::Snapshot,
    current: &str,
    cancel: &CancellationToken,
    mut progress: impl FnMut(&'static str, &'static str),
) -> Outcome<()> {
    if source.files != project::files(source.temp.path())? {
        return Err(STALE.into());
    }
    if project::version(&source.next)? <= project::version(current)? {
        return Err(STALE.into());
    }
    let node = cfg.tools.join("node/node.exe");
    if !node.is_absolute()
        || !node.is_file()
        || !cfg.rust.is_absolute()
        || !cfg.reference.is_absolute()
        || !cfg.sign_tool.is_absolute()
        || !cfg.sign_tool.is_file()
    {
        return Err(TOOL.into());
    }
    let fallback = project::package(dir, current)?;
    dendro_system::verify_development(&fallback, current).map_err(|_| {
        "Le paquet de secours signé de la version actuelle manque ou est invalide.".to_string()
    })?;
    let task = Builder::new()
        .prefix("job-")
        .tempdir_in(dir)
        .map_err(|_| CACHE)?;
    let work = prepare(dir)?;
    let runner = task.path().join("build.cjs");
    let config = task.path().join("job.json");
    let log = dir.join("build.log");
    fs::write(&runner, RUNNER).map_err(|_| CACHE)?;
    write_atomic(&log, b"Initialisation\n").map_err(|_| CACHE)?;
    write_json(
        &config,
        &serde_json::json!({
            "tools":cfg.tools,"rust":cfg.rust,"reference":cfg.reference,"signTool":cfg.sign_tool,
            "work":work,"version":source.next,"files":source.files,"source":source.temp.path(),"log":log
        }),
    )?;
    let stderr = fs::File::create(task.path().join("error.log")).map_err(|_| CACHE)?;
    let mut child = Command::new(node)
        .args([runner, config])
        .current_dir(task.path())
        .creation_flags(0x0800_0000)
        .env_remove("NODE_OPTIONS")
        .env_remove("NODE_PATH")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(stderr)
        .spawn()
        .map_err(|_| TOOL)?;
    let group = match worker_group(&child) {
        Ok(group) => group,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
    };
    if cancel.is_cancelled() {
        return Err(CANCELLED.into());
    }
    child
        .stdin
        .take()
        .ok_or(BUILD)?
        .write_all(&[1])
        .map_err(|_| BUILD)?;
    let output = child.stdout.take().ok_or(BUILD)?;
    let (send, events) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    let mut count = 0;
    let start = Instant::now();
    let status = loop {
        if cancel.is_cancelled() || start.elapsed() > Duration::from_secs(3600) {
            drop(group);
            let _ = child.wait();
            return Err(if cancel.is_cancelled() {
                CANCELLED
            } else {
                "Durée maximale de compilation atteinte (une heure)."
            }
            .into());
        }
        match events.recv_timeout(Duration::from_millis(150)) {
            Ok(line) => {
                if let Some((step, note)) = STEPS.get(count).copied() {
                    if line == step {
                        progress(step, note);
                        count += 1;
                    }
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                if let Some(status) = child.try_wait().map_err(|_| BUILD)? {
                    break status;
                }
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
    };
    drop(group);
    if !status.success() || count != STEPS.len() {
        if let Ok(reason) = fs::read_to_string(task.path().join("error.log")) {
            if reason.contains("Espace libre insuffisant") {
                return Err("Espace insuffisant. Libère de la place sur le disque Windows.".into());
            }
            if let Ok(mut log) = fs::OpenOptions::new().append(true).open(log) {
                let _ = writeln!(log, "\n{reason}");
            }
        }
        return Err(BUILD.into());
    }
    if cancel.is_cancelled() {
        return Err(CANCELLED.into());
    }
    publish(dir, &work, source, current)
}
const CANCELLED: &str = "Compilation annulée. La version installée reste active.";

// This job owns only the worker launched here and its children. The worker
// waits for the stdin handshake, so cancellation can also stop Cargo and npm.
fn worker_group(child: &std::process::Child) -> Outcome<OwnedHandle> {
    unsafe {
        let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if raw.is_null() {
            return Err(TOOL.into());
        }
        let job = OwnedHandle::from_raw_handle(raw);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&info) as u32,
        ) == 0
            || AssignProcessToJobObject(raw, child.as_raw_handle()) == 0
        {
            return Err("Impossible d’isoler les processus de compilation sur ce PC.".into());
        }
        Ok(job)
    }
}
const STEPS: [(&str, &str); 5] = [
    ("prepare", "Préparation d’un dossier de compilation séparé."),
    ("dependencies", "Préparation des dépendances sur Windows."),
    ("tests", "Tests de l’interface, du moteur et des modules…"),
    (
        "compile",
        "Tests réussis. Compilation et signature sur ce PC…",
    ),
    (
        "verify",
        "Vérification de la distribution et des signatures…",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unmarked_folders_are_preserved_and_cache_rotation_drops_old_sources() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        let work = p.join("work");
        fs::create_dir(&work).unwrap();
        fs::write(work.join("mine"), b"keep").unwrap();
        assert!(prepare(p).is_err());
        assert_eq!(fs::read(work.join("mine")).unwrap(), b"keep");
        let d = tempfile::tempdir().unwrap();
        let work = prepare(d.path()).unwrap();
        fs::create_dir_all(work.join("src-tauri/target")).unwrap();
        fs::write(work.join("src-tauri/target/cache"), b"cache").unwrap();
        fs::write(work.join("old.rs"), b"delete").unwrap();
        assert_eq!(prepare(d.path()).unwrap(), work);
        assert!(work.join("src-tauri/target/cache").is_file());
        assert!(!work.join("old.rs").exists());
    }
}
