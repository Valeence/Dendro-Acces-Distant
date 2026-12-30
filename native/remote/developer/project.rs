use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::os::windows::fs::MetadataExt;
use tempfile::TempDir;
pub(super) type Files = BTreeMap<String, String>;
pub(super) struct Snapshot {
    pub temp: TempDir,
    pub version: String,
    pub next: String,
    pub files: Files,
    pub digest: String,
}
const VERSION: &str = "Version du projet invalide. Vérifie package.json sur le Mac.";
pub(super) fn version(text: &str) -> Outcome<[u16; 3]> {
    let mut parts = text.split('.');
    let mut v = [0; 3];
    for x in &mut v {
        *x = parts.next().ok_or(VERSION)?.parse().map_err(|_| VERSION)?;
    }
    if text != format!("{}.{}.{}", v[0], v[1], v[2]) {
        return Err(VERSION.into());
    }
    Ok(v)
}
pub(super) fn package(dir: &Path, name: &str) -> Outcome<PathBuf> {
    version(name)?;
    let versions = dir.join("versions");
    ensure(&versions).map_err(|_| LOCAL)?;
    Ok(versions.join(name))
}
pub(super) fn previous(dir: &Path, current: &str) -> Option<String> {
    let ver = version(current).ok()?;
    let path = dir.join("versions").join(current).join("previous.json");
    let rollback: String = read_json(&path, 64).ok()?;
    if version(&rollback).ok()? >= ver {
        return None;
    }
    let path = dir.join("versions").join(&rollback);
    (path.join("SHA256SUMS.txt.sig").is_file()
        && path
            .join(format!("Dendro-App-{rollback}-win-x64.zip"))
            .is_file())
    .then_some(rollback)
}
fn next(dir: &Path, current: &str, source: &str) -> Outcome<String> {
    let installed = version(current)?;
    let mut target = version(source)?.max(installed);
    for _ in 0..1024 {
        let name = format!("{}.{}.{}", target[0], target[1], target[2]);
        if target > installed && !package(dir, &name)?.try_exists().map_err(|_| LOCAL)? {
            return Ok(name);
        }
        target[2] = target[2].checked_add(1).ok_or(VERSION)?;
    }
    Err(VERSION.into())
}

pub(super) fn files(base: &Path) -> Outcome<Files> {
    fn visit(
        dir: &Path,
        base: &Path,
        data: &mut Files,
        total: &mut u64,
        depth: usize,
    ) -> Outcome<()> {
        if depth > 64 {
            return Err(SOURCE.into());
        }
        for entry in fs::read_dir(dir).map_err(|_| SOURCE)? {
            let path = entry.map_err(|_| SOURCE)?.path();
            let meta = fs::symlink_metadata(&path).map_err(|_| SOURCE)?;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(SOURCE.into());
            }
            if meta.is_dir() {
                visit(&path, base, data, total, depth + 1)?;
                continue;
            }
            if !meta.is_file() || meta.len() > 32 * 1024 * 1024 || data.len() >= 4096 {
                return Err(SOURCE.into());
            }
            *total += meta.len();
            if *total > 120 * 1024 * 1024 {
                return Err(SOURCE.into());
            }
            let rel = path
                .strip_prefix(base)
                .map_err(|_| SOURCE)?
                .to_str()
                .ok_or(SOURCE)?
                .replace('\\', "/");
            data.insert(
                rel,
                sha(&read_limited(&path, meta.len()).map_err(|_| SOURCE)?),
            );
        }
        Ok(())
    }
    let mut data = Files::new();
    visit(base, base, &mut data, &mut 0, 0)?;
    Ok(data)
}
fn changes(old: &Files, new: &Files) -> Vec<String> {
    old.keys()
        .chain(new.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|path| {
            let symbol = match (old.get(path), new.get(path)) {
                (Some(a), Some(b)) if a == b => return None,
                (None, _) => "+",
                (_, None) => "-",
                _ => "~",
            };
            Some(format!("{symbol} {path}"))
        })
        .collect()
}
pub(super) fn inspect(
    temp: TempDir,
    dir: &Path,
    current: &str,
) -> Outcome<(Snapshot, Vec<String>)> {
    let root = temp.path();
    let data: serde_json::Value =
        read_json(&root.join("package.json"), 1024 * 1024).map_err(|_| VERSION)?;
    if data["name"] != "dendro-app" {
        return Err("Le projet reçu n’est pas Dendro App.".into());
    }
    let src = data["version"].as_str().ok_or(VERSION)?.to_string();
    let next = next(dir, current, &src)?;
    let manifest = files(root)?;
    for file in [
        "package-lock.json",
        "src-tauri/tauri.conf.json",
        "src-tauri/Cargo.toml",
        "src-tauri/Cargo.lock",
        "system/Sources/Rust/Cargo.toml",
        "system/Sources/Rust/Cargo.lock",
        "src/lib/constants.ts",
        "scripts/package-windows.mjs",
        "src/Desktop.tsx",
    ] {
        if !manifest.contains_key(file) {
            return Err(format!(
                "Le projet est incomplet. Fichier manquant — {file}"
            ));
        }
    }
    for (name, pinned) in [
        (
            "signing/update-key.hex",
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../signing/update-key.hex")),
        ),
        (
            "signing/authenticode.sha256",
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../signing/authenticode.sha256")),
        ),
    ] {
        let found = read_limited(&root.join(name), 1024).map_err(|_| SOURCE)?;
        if found != pinned.as_bytes() {
            return Err("Les identités de signature ne correspondent pas à ce PC.".into());
        }
    }
    let digest = sha(&serde_json::to_vec(&manifest).map_err(|_| SOURCE)?);
    let base = read_json::<Files>(
        &package(dir, current)?.join("sources.json"),
        4 * 1024 * 1024,
    )
    .unwrap_or_default();
    let delta = changes(&base, &manifest);
    Ok((
        Snapshot {
            temp,
            files: manifest,
            digest,
            version: src,
            next,
        },
        delta,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_new_immutable_number_can_be_prepared() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        assert_eq!(next(p, "1.21.0", "1.20.0").unwrap(), "1.21.1");
        assert_eq!(next(p, "1.21.0", "1.22.0").unwrap(), "1.22.0");
        fs::create_dir(package(p, "1.21.1").unwrap()).unwrap();
        assert_eq!(next(p, "1.21.0", "1.21.0").unwrap(), "1.21.2");
        for bad in [
            "../1.0.0",
            "1.2",
            "3.04.1",
            "1.3.4.beta",
            "65536.0.0",
            "-1.0.0",
            "Z:\\",
        ] {
            assert!(package(p, bad).is_err());
        }
    }
    #[test]
    fn additions_changes_and_deletions_are_unambiguous() {
        let a = Files::from([
            ("a".into(), "1".into()),
            ("b".into(), "2".into()),
            ("d".into(), "4".into()),
        ]);
        let b = Files::from([
            ("a".into(), "1".into()),
            ("b".into(), "3".into()),
            ("c".into(), "5".into()),
        ]);
        assert_eq!(changes(&a, &b), ["~ b", "+ c", "- d"]);
    }
}
