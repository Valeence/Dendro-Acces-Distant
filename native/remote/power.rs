//! Wake a previously authenticated neighbour, or ask macOS for one explicitly
//! confirmed operation over the current SSH session. No terminal or saved sudo.
use super::{
    local, locked, quick, read_limited, root, terminal, timeout, write_atomic, Duration, Link,
    Mode, Profile, Remote, Result, Session,
};
use russh::ChannelMsg;
use serde::{Deserialize, Serialize};
use std::{
    net::{Ipv4Addr, UdpSocket},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager};
use zeroize::Zeroizing;

#[derive(Deserialize, Serialize)]
struct Neighbour {
    fingerprint: String,
    ip: Ipv4Addr,
    mac: [u8; 6],
}

fn packet(mac: [u8; 6]) -> Result<[u8; 102]> {
    if mac == [0; 6] || mac[0] & 1 != 0 {
        return Err("wake-setup");
    }
    let mut bytes = [0xff; 102];
    for copy in bytes[6..].chunks_exact_mut(6) {
        copy.copy_from_slice(&mac);
    }
    Ok(bytes)
}

// Only called after authentication, including one-click login. Keep the last
// address for .local names that stop resolving when the Mac goes to sleep.
pub(super) fn remember(root: &Path, session: &Session) {
    let Link::Local(link) = &session.worker else {
        return;
    };
    let Some((ip, mac)) = link.neighbour() else {
        return;
    };
    if packet(mac).is_err() {
        return;
    }
    let neighbour = Neighbour {
        ip,
        mac,
        fingerprint: session.fingerprint.clone(),
    };
    if let Ok(bytes) = serde_json::to_vec(&neighbour) {
        let _ = write_atomic(
            &session.profile.pin_path(root).with_extension("wake"),
            &bytes,
        );
    }
}

fn saved(root: &Path, profile: &Profile) -> Result<Neighbour> {
    if profile.mode != Mode::Local || Profile::load(root, Mode::Local)?.as_ref() != Some(profile) {
        return Err("wake-setup");
    }
    let bytes = read_limited(&profile.pin_path(root).with_extension("wake"), 512)
        .map_err(|_| "wake-setup")?;
    let target: Neighbour = serde_json::from_slice(&bytes).map_err(|_| "wake-setup")?;
    if !target.ip.is_private()
        || profile
            .target
            .parse::<Ipv4Addr>()
            .is_ok_and(|ip| ip != target.ip)
    {
        return Err("wake-setup");
    }
    if quick::pin(root, profile)? != target.fingerprint
        || local::linked_pin(root, profile)?.is_some_and(|pin| pin != target.fingerprint)
    {
        return Err("changed");
    }
    Ok(target)
}

#[tauri::command]
pub(crate) async fn remote_wake(app: AppHandle, profile: Profile) -> Result<()> {
    let state = app.state::<Remote>();
    let _guard = state.gate.try_lock().map_err(|_| "busy")?;
    if state.busy() {
        return Err("connected");
    }
    let target = saved(&root(&app), &profile)?;
    let bytes = packet(target.mac)?;
    let (source, broadcast) = local::broadcast_for(target.ip).map_err(|_| "wake-lan")?;
    let socket = UdpSocket::bind((source, 0)).map_err(|_| "wake-lan")?;
    socket.set_broadcast(true).map_err(|_| "wake-lan")?;
    socket
        .send_to(&bytes, (broadcast, 9))
        .map_err(|_| "wake-lan")?;
    Ok(()) // Delivery is unconfirmed until the normal SSH probe succeeds.
}

#[derive(Clone, Copy, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Action {
    Restart,
    Schedule { at: u64 },
}

impl Action {
    fn command(self, now: u64) -> Result<String> {
        // Only a bounded integer is interpolated. Let the Mac translate the
        // instant into pmset's local wall time, even across time zones.
        let operation = match self {
            Self::Restart => "exec /usr/bin/sudo -k -S -p \"\" -- /sbin/shutdown -r now".to_owned(),
            Self::Schedule { at } => {
                if !(60..=366 * 86400).contains(&at.saturating_sub(now)) {
                    return Err("power-date");
                }
                format!(
                    r#"[ {at} -gt "$(/bin/date +%s)" ] || exit 4
stamp=$(/bin/date -r {at} "+%m/%d/%y %H:%M:%S") || exit 4
exec /usr/bin/sudo -k -S -p "" -- /usr/bin/pmset schedule wakeorpoweron "$stamp" Dendro"#
                )
            }
        };
        Ok(format!(
            r#"/bin/sh -c '[ "$(/usr/bin/uname -s)" = Darwin ] || exit 3
{operation}'"#
        ))
    }
}

async fn run(session: &Session, cmd: String, secret: Zeroizing<String>) -> Result<()> {
    if secret.is_empty() || secret.len() > 4096 || secret.contains(['\n', '\r', '\0']) {
        return Err("secret");
    }
    if locked(&session.transfer).is_some() {
        return Err("busy");
    }
    let mut ch = session
        .ssh
        .channel_open_session()
        .await
        .map_err(|_| "ssh")?;
    ch.exec(true, cmd).await.map_err(|_| "power-denied")?;
    terminal::accepted(&mut ch)
        .await
        .map_err(|_| "power-denied")?;
    // Non-PTY stdin only. Never include a password in argv, terminal history,
    // diagnostic output or saved credentials. Never replay after a disconnect.
    let mut line = Zeroizing::new(Vec::with_capacity(secret.len() + 1));
    line.extend_from_slice(secret.as_bytes());
    drop(secret);
    line.push(b'\n');
    ch.data(line.as_slice())
        .await
        .map_err(|_| "power-unknown")?;
    drop(line);
    ch.eof().await.map_err(|_| "power-unknown")?;
    while let Some(message) = ch.wait().await {
        match message {
            ChannelMsg::ExitStatus { exit_status } => {
                return match exit_status {
                    0 => Ok(()),
                    3 => Err("macos"),
                    4 => Err("power-date"),
                    _ => Err("power-denied"),
                }
            }
            ChannelMsg::Close | ChannelMsg::ExitSignal { .. } => break,
            _ => {}
        }
    }
    Err("power-unknown")
}

#[tauri::command]
pub(crate) async fn remote_power(
    app: AppHandle,
    id: u64,
    action: Action,
    confirmed: bool,
    secret: String,
) -> Result<()> {
    let secret = Zeroizing::new(secret);
    if !confirmed {
        return Err("cancelled");
    }
    let state = app.state::<Remote>();
    let _guard = state.gate.try_lock().map_err(|_| "busy")?;
    let session = state.current(id)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "power-date")?;
    let cmd = action.command(now.as_secs())?;
    let result = tokio::select! {
        _ = session.stop.cancelled() => Err("power-unknown"),
        result = timeout(Duration::from_secs(20), run(&session, cmd, secret)) =>
            result.map_err(|_| "power-unknown")?,
    };
    if result.is_ok() && matches!(action, Action::Restart) {
        super::remote_disconnect(app.clone()).await?;
    }
    result
}

#[cfg(test)]
pub(super) async fn check_fixture(session: &Session) {
    // The test peer only inspects the request bytes. It never runs a command.
    let request = |action: Action, secret: &str| {
        run(
            session,
            action.command(1_800_000_000).unwrap(),
            Zeroizing::new(secret.into()),
        )
    };
    let restart = Action::Restart;
    let schedule = Action::Schedule { at: 1_800_003_600 };
    assert_eq!(request(restart, "bad\nline").await, Err("secret"));
    let (guard, _) = super::files::Transfer::start(session, || {}).unwrap();
    assert_eq!(request(restart, "testing-only").await, Err("busy"));
    drop(guard);
    assert_eq!(request(restart, "denied").await, Err("power-denied"));
    assert_eq!(request(restart, "no-status").await, Err("power-unknown"));
    assert_eq!(request(schedule, "testing-only").await, Ok(()));
    assert_eq!(request(restart, "testing-only").await, Ok(()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_unicast_mac_can_be_woken() {
        let mac = [0x02, 0xab, 0, 0, 1, 42];
        let bytes = packet(mac).unwrap();
        assert_eq!(&bytes[..6], &[0xff; 6]);
        assert_eq!(&bytes[6..], mac.repeat(16));
        for invalid in [[0; 6], [0xff; 6], [1, 0, 0, 0, 0, 0]] {
            assert!(packet(invalid).is_err());
        }
    }

    #[test]
    fn wake_binds_to_the_saved_local_profile_and_host_key() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut profile = super::super::tests::lan_profile();
        profile.save(root).unwrap();
        let pin = profile.pin_path(root);
        let mut target = Neighbour {
            fingerprint: format!("SHA256:{}", "W".repeat(43)),
            ip: profile.target.parse().unwrap(),
            mac: [2, 3, 4, 5, 6, 7],
        };
        std::fs::write(&pin, &target.fingerprint).unwrap();
        assert!(matches!(saved(root, &profile), Err("wake-setup")));
        let write = |t: &Neighbour| {
            std::fs::write(pin.with_extension("wake"), serde_json::to_vec(t).unwrap()).unwrap()
        };
        write(&target);
        assert_eq!(saved(root, &profile).unwrap().mac, target.mac);
        assert!(saved(root, &super::super::tests::profile()).is_err());
        target.ip = Ipv4Addr::new(192, 168, 9, 8);
        write(&target);
        assert!(saved(root, &profile).is_err());
        target.ip = profile.target.parse().unwrap();
        write(&target);
        std::fs::write(&pin, format!("SHA256:{}", "Z".repeat(43))).unwrap();
        assert!(matches!(saved(root, &profile), Err("changed")));
        profile.user = "other".into();
        assert!(matches!(saved(root, &profile), Err("wake-setup")));
    }

    #[test]
    fn only_fixed_operations_and_future_instants() {
        let now = 1_800_000_000;
        for at in [0, now, now + 59, now + 367 * 86400, u64::MAX] {
            assert_eq!(Action::Schedule { at }.command(now), Err("power-date"));
        }
        let schedule = Action::Schedule { at: now + 3600 }.command(now).unwrap();
        assert!(schedule.contains("/bin/date -r 1800003600"));
        assert!(schedule.contains("pmset schedule wakeorpoweron"));
        assert!(!schedule.contains("shutdown"));
        assert!(Action::Restart
            .command(now)
            .unwrap()
            .contains("/sbin/shutdown -r now"));
        assert!(serde_json::from_str::<Action>(r#"{"kind":"shell"}"#).is_err());
        assert!(serde_json::from_str::<Action>(r#"{"kind":"schedule","at":"now"}"#).is_err());
    }
}
