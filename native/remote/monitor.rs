//! Metrics are fetched on demand from standard macOS programs. No agent.
use super::{session, timeout, Duration, Result, Session};
use russh::ChannelMsg;
use serde::Serialize;
use std::time::Instant;
use tauri::{AppHandle, Manager};

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Metrics {
    os: String,
    name: String,
    model: String,
    chip: String,
    cores: Option<u32>,
    uptime: Option<u64>,
    ram: Option<u64>,
    used: Option<u64>,
    memory: Option<Memory>,
    disk: Option<u64>,
    free: Option<u64>,
    cpu: Option<f64>,
    processes: Option<u32>,
    latency: u64,
}
#[derive(Clone, Debug, Serialize)]
struct Memory {
    apps: u64,
    wired: u64,
    compressed: u64,
    cached: Option<u64>,
}
impl Memory {
    fn used(&self) -> u64 {
        self.apps + self.wired + self.compressed
    }

    // One vm_stat snapshot, so the four counters refer to the same instant.
    // The compressed footprint is the physical size, not "Pages stored".
    fn from_vm_stat(text: &str, ram: u64) -> Option<Self> {
        let (_, stats) = text.rsplit_once("Mach Virtual Memory Statistics:")?;
        let (header, rows) = stats.split_once('\n')?;
        let size = header
            .trim()
            .strip_prefix("(page size of ")?
            .strip_suffix(" bytes)")?
            .trim()
            .parse::<u64>()
            .ok()?;
        if !size.is_power_of_two() || !(4096..=65536).contains(&size) {
            return None;
        }
        let pages = |key: &str| -> Option<u64> {
            let mut fields = rows
                .lines()
                .filter_map(|line| line.split_once(':'))
                .filter(|(k, _)| k.trim() == key);
            let value = fields.next()?.1.trim();
            if fields.next().is_some() {
                return None;
            }
            let digits = value.strip_suffix('.').unwrap_or(value);
            let n = digits.parse::<u64>().ok()?;
            (n <= ram / size).then_some(n)
        };
        // File-backed pages never enter the app count. Purgeable pages
        // are reclaimable, not memory the apps need to keep resident.
        let purgeable = pages("Pages purgeable")?;
        let apps = pages("Anonymous pages")?.checked_sub(purgeable)?;
        let wired = pages("Pages wired down")?;
        let compressed = pages("Pages occupied by compressor")?;
        let total = apps.checked_add(wired)?.checked_add(compressed)?;
        if total > ram / size {
            return None;
        }
        // Cache is informative only. A missing file-backed counter should
        // never suppress an otherwise valid measurement of memory in use.
        let cached = pages("File-backed pages")
            .and_then(|files| files.checked_add(purgeable))
            .filter(|&n| n <= ram / size - total)
            .map(|n| n * size);
        Some(Self {
            cached,
            apps: apps * size,
            wired: wired * size,
            compressed: compressed * size,
        })
    }
}
pub(super) fn parse(text: &str, latency: u64) -> Result<Metrics> {
    let get = |key: &str| {
        text.lines()
            .filter_map(|s| s.split_once('='))
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.trim())
            .unwrap_or("")
    };
    let clean = |key: &str| {
        get(key)
            .chars()
            .filter(|c| !c.is_control())
            .take(96)
            .collect::<String>()
    };
    let number = |key: &str| get(key).parse::<u64>().ok();
    let os = clean("os");
    if os.is_empty() || !os.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return Err("macos");
    }
    let ram = number("ram").filter(|n| *n > 0);
    let memory = ram.and_then(|total| Memory::from_vm_stat(text, total));
    let disk = number("disk").filter(|n| *n > 0);
    Ok(Metrics {
        os,
        name: clean("name"),
        model: clean("model"),
        chip: clean("chip"),
        cores: get("cores").parse().ok(),
        cpu: get("cpu")
            .parse::<f64>()
            .ok()
            .filter(|v| (0.0..=100.0).contains(v)),
        used: memory.as_ref().map(Memory::used),
        memory,
        ram,
        free: number("free").filter(|v| disk.is_some_and(|n| *v <= n)),
        disk,
        processes: get("processes").parse().ok(),
        uptime: number("uptime"),
        latency,
    })
}
impl Session {
    async fn snapshot(&self) -> Result<Metrics> {
        let start = Instant::now();
        let mut channel = self.ssh.channel_open_session().await.map_err(|_| "ssh")?;
        let latency = start.elapsed().as_millis() as u64;
        channel
            .exec(true, "/bin/sh -s")
            .await
            .map_err(|_| "metrics")?;
        super::terminal::accepted(&mut channel)
            .await
            .map_err(|_| "metrics")?;
        channel
            .data_bytes(include_str!("mac.sh").replace("\r\n", "\n"))
            .await
            .map_err(|_| "metrics")?;
        channel.eof().await.map_err(|_| "metrics")?;
        let mut data = Vec::new();
        let mut status = None;
        while let Some(message) = channel.wait().await {
            match message {
                ChannelMsg::Data { data: bytes } => {
                    if data.len() + bytes.len() > 16384 {
                        return Err("metrics");
                    }
                    data.extend_from_slice(&bytes);
                }
                ChannelMsg::ExitStatus { exit_status } => status = Some(exit_status),
                ChannelMsg::Close => break,
                _ => {}
            }
        }
        match status {
            Some(3) => return Err("macos"),
            Some(0) | None => {}
            _ => return Err("metrics"),
        }
        parse(&String::from_utf8_lossy(&data), latency)
    }
    pub(super) async fn metrics(&self, refresh: bool) -> Result<Metrics> {
        let requested = Instant::now();
        let mut cache = self.monitor.lock().await;
        if let Some((at, data)) = cache.as_ref() {
            // Timed and manual refreshes bypass the passive cache. Concurrent
            // requests share the snapshot completed while they were waiting.
            if *at >= requested || (!refresh && at.elapsed() < Duration::from_secs(5)) {
                return Ok(data.clone());
            }
        }
        let m = timeout(Duration::from_secs(15), self.snapshot())
            .await
            .map_err(|_| "ssh-timeout")??;
        *cache = Some((Instant::now(), m.clone()));
        Ok(m)
    }
}
#[tauri::command]
pub(crate) async fn remote_metrics(
    app: AppHandle,
    id: u64,
    refresh: Option<bool>,
) -> Result<Metrics> {
    let window = app.get_webview_window("main").ok_or("hidden")?;
    if !window.is_visible().unwrap_or(false) || window.is_minimized().unwrap_or(true) {
        return Err("hidden");
    }
    let s = session(&app, id)?;
    let metrics = s.metrics(refresh.unwrap_or(false)).await?;
    if !metrics.name.is_empty() {
        let root = super::root(&app);
        let path = s.profile.pin_path(&root).with_extension("name");
        if super::storage(&root).is_ok() {
            let _ = super::write_atomic(&path, metrics.name.as_bytes());
        }
    }
    Ok(metrics)
}
