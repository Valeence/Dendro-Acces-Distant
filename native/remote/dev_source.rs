//! Pull a bounded working-tree snapshot over a separate channel of the paired
//! SSH session. No path, script or command comes from the WebView. Validate the
//! entire frame sequence before writing any file to the fresh staging folder.
use super::{files::Transfer, quick, root, terminal, Remote, Session};
use russh::ChannelMsg;
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

const MAX_FILES: usize = 4096;
const MAX_NAME: usize = 512;
const MAX_FILE: usize = 32 * 1024 * 1024;
const MAX_TOTAL: usize = 120 * 1024 * 1024;
const MAGIC: &[u8] = b"DendroSources/1\n";
const MAX_WIRE: usize = MAGIC.len() + (MAX_NAME + 8) * MAX_FILES + MAX_TOTAL + 8;
const OFFLINE: &str = "Reconnecte le Mac avant de récupérer le projet.";
const BUSY: &str = "Attends la fin du transfert ou de l’opération en cours.";
const PAIR: &str = "Associe ce Mac avec la connexion en un clic avant de récupérer le projet.";
const INVALID: &str = "Copie du projet Mac incomplète ou invalide. Réessaie.";
const PROJECT: &str = "Ouvre le dépôt Git Dendro App dans ~/Developer/Dendro-App sur le Mac.";
const UNSAFE: &str =
    "Le projet contient un lien, un nom incompatible ou deux chemins identiques sous Windows.";
const LIMIT: &str =
    "Le projet dépasse la limite de 4 096 fichiers, 32 Mio par fichier ou 120 Mio au total.";
const CANCEL: &str = "Récupération du projet interrompue.";
const TIMEOUT: &str = "Le Mac met trop de temps à envoyer le projet. Réessaie.";
const LOCAL: &str =
    "Impossible d’écrire dans le dossier de préparation Windows. Vérifie l’espace disponible.";

// Apply the same exclusions before the Mac reads a file and on receipt.
// In particular, never accept tool caches or credential stores from the Mac.
const SKIP: &str = "node_modules target obj bin dist dist-installer coverage artifacts captures local-captures pending-captures __pycache__ sauvegardes desktop.ini credentials credentials.json credentials.txt credentials.toml";
const EXT: &str = "app msi dmg exe dll zip pdb tmp bak dmp etl log key pem crt cer pfx p12 p8 pk8 pkcs8 private dpapi conf pin dendro-key mobileprovision user suo dmod keychain keychain-db";
const DOT: &str = ".gitignore .gitattributes .editorconfig .cargo .github";
const EXACT: &str = "src-tauri/artifact-signing.metadata.json profils.xml luminosite.txt mises-a-jour.txt configuration-3d.json vue-3d.json catalogue-3d.json ventilation-autonome.json ventilation-demarrage.json ventilation-reprise.txt centrecs2.largeur.txt fenetre.json catalogue-pilotes.json imported.txt modules.json";
const SECRET: &str = "secret secrets token id_rsa id_dsa id_ed25519 id_ecdsa privatekey password";

fn script() -> String {
    include_str!("dev_source.pl")
        .replace("\r\n", "\n")
        .replace("__SKIP__", SKIP)
        .replace("__EXT__", EXT)
        .replace("__DOT__", DOT)
        .replace("__EXACT__", EXACT)
        .replace("__SECRET__", SECRET)
}

fn listed(list: &str, item: &str) -> bool {
    list.split_ascii_whitespace().any(|entry| entry == item)
}

fn allowed(name: &str) -> bool {
    let path = name.to_ascii_lowercase();
    if path.matches('/').count() > 24
        || listed(EXACT, &path)
        || ["public/ocr", "src-tauri/gen", "macos/dendroscreen/build"]
            .iter()
            .any(|p| {
                path == *p
                    || path
                        .strip_prefix(*p)
                        .is_some_and(|tail| tail.starts_with('/'))
            })
        || (path.starts_with("signing/")
            && !matches!(
                path.as_str(),
                "signing/update-key.hex" | "signing/authenticode.sha256"
            ))
    {
        return false;
    }
    path.split('/').all(|part| {
        let stem = part.split('.').next().unwrap_or_default();
        let base = stem.trim_end();
        let port = base
            .strip_prefix("com")
            .or_else(|| base.strip_prefix("lpt"));
        super::files::valid_name(part)
            && !part.contains(['\\', ':', '*', '?', '"', '<', '>', '|', '~'])
            && !part.ends_with(['.', ' '])
            && !matches!(base, "con" | "prn" | "nul" | "aux" | "conin$" | "conout$")
            && !port.is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
            && (!part.starts_with('.') || listed(DOT, part))
            && !listed(SKIP, part)
            && !listed(SECRET, stem)
            && !part
                .rsplit_once('.')
                .is_some_and(|(_, ext)| listed(EXT, ext))
    })
}

fn take<'a>(input: &mut &'a [u8], size: usize) -> Result<&'a [u8], String> {
    let (piece, tail) = input.split_at_checked(size).ok_or(INVALID)?;
    *input = tail;
    Ok(piece)
}

fn decode(data: &[u8]) -> Result<Vec<(&str, &[u8])>, String> {
    let mut input = data.strip_prefix(MAGIC).ok_or(INVALID)?;
    let mut entries = Vec::new();
    let mut names = HashMap::new();
    let mut total = 0;
    loop {
        let header = take(&mut input, 8)?;
        let name_len = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
        let size = u32::from_be_bytes(header[4..].try_into().unwrap()) as usize;
        if name_len == 0 {
            if size != 0 || !input.is_empty() {
                return Err(INVALID.into());
            }
            break;
        }
        if name_len > MAX_NAME
            || size > MAX_FILE
            || total + size > MAX_TOTAL
            || entries.len() >= MAX_FILES
        {
            return Err(LIMIT.into());
        }
        total += size;
        let name = std::str::from_utf8(take(&mut input, name_len)?).map_err(|_| UNSAFE)?;
        if !allowed(name) {
            return Err(UNSAFE.into());
        }
        // Reject collisions even in ancestor names (e.g. src/A + Src/B),
        // duplicate entries and a file replacing a directory, in either order.
        for (i, _) in name.match_indices('/') {
            let dir = &name[..i];
            if names
                .insert(dir.to_uppercase(), (dir, true))
                .is_some_and(|old| old != (dir, true))
            {
                return Err(UNSAFE.into());
            }
        }
        if names.insert(name.to_uppercase(), (name, false)).is_some() {
            return Err(UNSAFE.into());
        }
        entries.push((name, take(&mut input, size)?));
    }
    if !["package.json", "src-tauri/Cargo.toml"]
        .iter()
        .all(|required| entries.iter().any(|(path, _)| path == required))
    {
        return Err(PROJECT.into());
    }
    Ok(entries)
}

fn extract(data: &[u8], dest: &Path, cancel: &CancellationToken) -> Result<(), String> {
    let started = Instant::now();
    let entries = decode(data)?;
    crate::modules::ensure(dest).map_err(|_| LOCAL)?;
    if fs::read_dir(dest).map_err(|_| LOCAL)?.next().is_some() {
        return Err(LOCAL.into());
    }
    for (name, bytes) in entries {
        if cancel.is_cancelled() {
            return Err(CANCEL.into());
        }
        if started.elapsed() > Duration::from_secs(120) {
            return Err(TIMEOUT.into());
        }
        let mut path = dest.to_path_buf();
        let mut parts = name.split('/').peekable();
        while let Some(part) = parts.next() {
            path.push(part);
            if parts.peek().is_some() {
                // Checks symlink_metadata and rejects all reparse points.
                crate::modules::ensure(&path).map_err(|_| LOCAL)?;
            }
        }
        let mut out = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)
            .map_err(|_| LOCAL)?;
        out.write_all(bytes).map_err(|_| LOCAL)?;
    }
    Ok(())
}

async fn snapshot(channel: &mut russh::Channel<russh::client::Msg>) -> Result<Vec<u8>, String> {
    channel
        .exec(
            true,
            r#"/usr/bin/env -i HOME="$HOME" PATH=/usr/bin:/bin LC_ALL=C /usr/bin/perl -"#,
        )
        .await
        .map_err(|_| OFFLINE)?;
    terminal::accepted(channel).await.map_err(|_| OFFLINE)?;
    channel.data_bytes(script()).await.map_err(|_| OFFLINE)?;
    channel.eof().await.map_err(|_| OFFLINE)?;
    let mut data = Vec::new();
    let mut status = None;
    while let Some(msg) = channel.wait().await {
        match msg {
            ChannelMsg::Data { data: bytes } => {
                if bytes.len() > MAX_WIRE - data.len() {
                    return Err(LIMIT.into());
                }
                data.extend_from_slice(&bytes);
            }
            ChannelMsg::ExitStatus { exit_status } if status.is_none() => {
                status = Some(exit_status)
            }
            ChannelMsg::Close => break,
            ChannelMsg::Eof
            | ChannelMsg::ExtendedData { .. }
            | ChannelMsg::WindowAdjusted { .. } => {}
            _ => return Err(INVALID.into()),
        }
    }
    match status {
        Some(0) => Ok(data),
        Some(41) => Err(PROJECT.into()),
        Some(42) => Err("Git ne peut pas lire le dépôt sur le Mac. Vérifie les outils de développement Apple.".into()),
        Some(43) => Err(UNSAFE.into()),
        Some(44) => Err("Le projet a changé pendant le transfert. Termine les modifications sur le Mac puis réessaie.".into()),
        Some(45) => Err(LIMIT.into()),
        Some(46) => Err("Résous les conflits Git sur le Mac avant de récupérer le projet.".into()),
        Some(126 | 127) => Err("L’outil Perl fourni avec macOS est indisponible sur le Mac.".into()),
        _ => Err(INVALID.into()),
    }
}

pub(super) async fn receive_session(s: &Session, dest: &Path) -> Result<(), String> {
    let cancel = super::locked(&s.transfer)
        .clone()
        .unwrap_or_else(|| s.stop.child_token());
    let mut channel = timeout(Duration::from_secs(15), s.ssh.channel_open_session())
        .await
        .map_err(|_| TIMEOUT)?
        .map_err(|_| OFFLINE)?;
    let received = tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(CANCEL.to_string()),
        result = timeout(Duration::from_secs(180), snapshot(&mut channel)) =>
            result.unwrap_or_else(|_| Err(TIMEOUT.into())),
    };
    if received.is_err() {
        let _ = timeout(Duration::from_secs(1), channel.close()).await;
    }
    let bytes = received?;
    let folder = dest.to_owned();
    let token = cancel.child_token();
    let _stop_if_dropped = token.clone().drop_guard();
    tokio::task::spawn_blocking(move || extract(&bytes, &folder, &token))
        .await
        .map_err(|_| INVALID)??;
    if cancel.is_cancelled() {
        return Err(CANCEL.into());
    }
    Ok(())
}

pub(crate) async fn receive(app: &AppHandle, id: u64, dest: &Path) -> Result<(), String> {
    let active;
    let (_guard, _) = {
        let state = app.state::<Remote>();
        let _gate = state.gate.try_lock().map_err(|_| BUSY)?;
        active = state.current(id).map_err(|_| OFFLINE)?;
        let base = root(app);
        if quick::pin(&base, &active.profile).map_err(|_| PAIR)? != active.fingerprint
            || !quick::Slot::new(&base, &active.profile, &active.fingerprint)
                .and_then(|slot| slot.read())
                .map_err(|_| PAIR)?
                .is_some_and(|key| key.active && key.source == active.worker.source())
        {
            return Err(PAIR.into());
        }
        Transfer::start(&active, || crate::desktop::transfer_activity(app)).map_err(|_| BUSY)?
    };
    if crate::desktop::updating(app) {
        return Err(BUSY.into());
    }
    receive_session(&active, dest).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(data: &mut Vec<u8>, name: &str, body: &[u8]) {
        data.extend_from_slice(&(name.len() as u32).to_be_bytes());
        data.extend_from_slice(&(body.len() as u32).to_be_bytes());
        data.extend_from_slice(name.as_bytes());
        data.extend_from_slice(body);
    }

    fn project(extra: &[(&str, &[u8])]) -> Vec<u8> {
        let mut data = MAGIC.to_vec();
        record(&mut data, "package.json", br#"{"name":"dendro-app"}"#);
        record(&mut data, "src-tauri/Cargo.toml", b"[package]\n");
        for (name, body) in extra {
            record(&mut data, name, body);
        }
        record(&mut data, "", b"");
        data
    }

    #[test]
    fn snapshot_preserves_file_contents_and_never_overwrites() {
        let folder = tempfile::tempdir().unwrap();
        let data = project(&[
            (".cargo/config.toml", b""),
            ("src-tauri/src/credentials.rs", b"// source\r\n"),
            ("signing/update-key.hex", b"public"),
            ("signing/authenticode.sha256", b"public"),
            ("docs/images/été à Paris.png", b"\x89PNG\0\0\xff"),
            ("LICENSE", b"license"),
            ("src/empty", b""),
        ]);
        let token = CancellationToken::new();
        extract(&data, folder.path(), &token).unwrap();
        for (file, bytes) in decode(&data).unwrap() {
            assert_eq!(fs::read(folder.path().join(file)).unwrap(), bytes);
        }
        fs::write(folder.path().join("package.json"), "keep").unwrap();
        assert!(extract(&data, folder.path(), &token).is_err());
        assert_eq!(
            fs::read(folder.path().join("package.json")).unwrap(),
            b"keep"
        );
        let text = script();
        assert!(!text.contains("__SKIP__") && !text.contains("__EXT__"));
        assert!(text.contains("ls-files") && text.contains("node_modules"));
    }

    #[test]
    fn unsafe_or_private_paths_reject_the_whole_snapshot_before_writing() {
        let folder = tempfile::tempdir().unwrap();
        let token = CancellationToken::new();
        for path in [
            "..",
            "../outside",
            "a/../outside",
            "./src",
            "dir/",
            "C:/evil",
            r"C:\evil",
            r"\\?\UNC\server\folder",
            "folder//file",
            "/root",
            "src/hidden:stream",
            "AUX.txt",
            "con .rs",
            "nul",
            "LPT¹.md",
            "com2",
            "CONOUT$",
            "src/short~1",
            "src/NUL.rb",
            "src/a.",
            "src/dir /file",
            "src/na?me",
            "src/dir\u{202e}.exe",
            "src/zero\0byte",
            "a/.git/config",
            ".env",
            ".env.local",
            ".npmrc",
            ".cargo/credentials.toml",
            ".ssh/id_ed25519",
            "key.pem",
            "account.P12",
            "node_modules/foo",
            "src-tauri/target/debug/foo",
            "system/obj/deps",
            "artifacts/source",
            "macos/DendroScreen/Build/foo",
            "public/ocr/index",
            "signing/another-file",
            "src-tauri/artifact-signing.metadata.json",
            "cache/secret.txt",
            "api/credentials.json",
            "src/id_rsa.pub",
            "a/.DS_Store",
        ] {
            let data = project(&[(path, b"secret")]);
            assert!(extract(&data, folder.path(), &token).is_err(), "{path:?}");
            assert!(fs::read_dir(folder.path()).unwrap().next().is_none());
        }
    }

    #[test]
    fn duplicates_conflicts_and_incomplete_transfers_are_rejected() {
        for (a, b) in [
            ("src/a", "src/a"),
            ("src/hello", "src/HELLO"),
            ("src/a", "SRC/b"),
            ("src/a", "src/a/b"),
            ("src/a/b", "src/a"),
            ("src/à.txt", "src/À.txt"),
        ] {
            assert!(decode(&project(&[(a, b"a"), (b, b"b")])).is_err());
        }
        let mut data = project(&[]);
        for i in 0..data.len() {
            assert!(decode(&data[..i]).is_err());
        }
        data.push(0);
        assert!(decode(&data).is_err());

        let mut wrong = MAGIC.to_vec();
        record(&mut wrong, "package.json", b"");
        record(&mut wrong, "", b"");
        assert_eq!(decode(&wrong).unwrap_err(), PROJECT);
        let mut oversized = MAGIC.to_vec();
        record(&mut oversized, "x", b"");
        oversized[MAGIC.len() + 4..MAGIC.len() + 8].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(decode(&oversized).unwrap_err(), LIMIT);
        let mut many = MAGIC.to_vec();
        for i in 0..=MAX_FILES {
            record(&mut many, &format!("src/{i}"), b"");
        }
        assert_eq!(decode(&many).unwrap_err(), LIMIT);
    }

    #[test]
    fn cancelled_snapshot_does_not_start_writing() {
        let folder = tempfile::tempdir().unwrap();
        let token = CancellationToken::new();
        token.cancel();
        assert_eq!(
            extract(&project(&[]), folder.path(), &token).unwrap_err(),
            CANCEL
        );
        assert!(fs::read_dir(folder.path()).unwrap().next().is_none());
    }
}
