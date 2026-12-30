use super::*;
use tokio::io::AsyncBufReadExt;

use std::sync::atomic::{AtomicU16, Ordering};
static PORT: AtomicU16 = AtomicU16::new(0);
pub(crate) fn set_fixture_port(port: u16) {
    PORT.store(port, Ordering::SeqCst);
}

// The debug integration executable can map one synthetic host to a loopback-only Mac.
pub(super) fn local_fixture(p: &Profile) -> Option<std::net::SocketAddr> {
    if p.mode != Mode::Local || p.target != "dendro-qa.local" || p.user != "fixture" {
        return None;
    }
    let port = PORT.load(Ordering::SeqCst);
    if port == 0 || p.port != port {
        return None;
    }
    Some(std::net::SocketAddr::from(([127, 0, 0, 1], port)))
}
pub(super) fn profile() -> Profile {
    Profile {
        mode: Mode::Wireguard,
        endpoint: "vpn.example.test:51820".into(),
        peer: STANDARD.encode([1u8; 32]),
        address: "10.217.5.2".into(),
        target: "10.217.5.1".into(),
        port: 22,
        user: "fixture".into(),
    }
}
pub(super) fn lan_profile() -> Profile {
    Profile {
        mode: Mode::Local,
        endpoint: String::new(),
        peer: String::new(),
        address: String::new(),
        target: "192.168.9.4".into(),
        port: 22,
        user: "fixture".into(),
    }
}
#[test]
fn profiles_and_trust_stay_separate() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut vpn = profile();
    vpn.endpoint = "192.168.9.4:51820".into();
    let local = lan_profile();
    vpn.save(root).unwrap();
    assert!(local::suggestion(root).unwrap().is_none());
    let fp = format!("SHA256:{}", "A".repeat(43));
    std::fs::write(vpn.pin_path(root), &fp).unwrap();
    assert_eq!(
        local::suggestion(root).unwrap(),
        Some((local.clone(), fp.clone()))
    );
    assert_eq!(local::linked_pin(root, &local).unwrap(), Some(fp));
    assert_ne!(vpn.pin_path(root), local.pin_path(root));
    assert!(Profile::load(root, Mode::Local).unwrap().is_none());
    local.save(root).unwrap();
    assert_eq!(
        Profile::load(root, Mode::Local).unwrap(),
        Some(local.clone())
    );
    assert_eq!(
        Profile::load(root, Mode::Wireguard).unwrap(),
        Some(vpn.clone())
    );
    let mut edited = local.clone();
    edited.target = "mac.local".into();
    assert_eq!(local::linked_pin(root, &edited).unwrap(), None);
    edited.peer = vpn.peer.clone();
    assert_eq!(edited.validate(), Err("profile"));
    let mut malformed = serde_json::to_value(&local).unwrap();
    malformed["mode"] = "automatic".into();
    assert!(serde_json::from_value::<Profile>(malformed).is_err());
    std::fs::copy(
        root.join("remote/profile.json"),
        root.join("remote/local.json"),
    )
    .unwrap();
    assert_eq!(Profile::load(root, Mode::Local), Err("profile"));
}
pub(super) fn different_peer() -> String {
    STANDARD.encode([7u8; 32])
}
#[test]
fn allowed_targets_and_inputs() {
    let mut p = profile();
    p.validate().unwrap();
    for host in [
        "127.0.0.1",
        "8.8.8.8",
        "169.254.1.1",
        "fe80::1",
        "10.217.5.2",
        "::ffff:10.1.2.3",
        "10.0.0.1\nbad",
    ] {
        p.target = host.to_string();
        assert_eq!(p.validate(), Err("address"));
    }
    p.target = "fd00::7".into();
    p.address = "fd00::9".into();
    p.endpoint = "[2001:db8::1]:51820".into();
    p.validate().unwrap();
    p.endpoint = "vpn.local:51820\nanother".into();
    assert_eq!(p.validate(), Err("endpoint"));
    p = profile();
    p.peer = STANDARD.encode([0u8; 32]);
    assert_eq!(p.validate(), Err("peer"));
    p = profile();
    p.user = "bad\nname".into();
    assert_eq!(p.validate(), Err("user"));
}
#[test]
fn no_credentials_in_profile() {
    let dir = tempfile::tempdir().unwrap();
    let p = profile();
    p.save(dir.path()).unwrap();
    assert_eq!(
        Profile::load(dir.path(), Mode::Wireguard).unwrap(),
        Some(p.clone())
    );
    let mut json = serde_json::to_value(&p).unwrap();
    assert_eq!(json.as_object().unwrap().len(), 6);
    json["secret"] = "never save this".into();
    assert!(serde_json::from_value::<Profile>(json).is_err());
    let mut other = p.clone();
    other.port = 2222;
    assert_ne!(other.pin_path(dir.path()), p.pin_path(dir.path()));
}
#[test]
fn file_names_are_not_shell_commands_or_windows_paths() {
    for s in [
        "",
        ".",
        "..",
        "../name",
        "a/b",
        "a\0b",
        "disque\n",
        "A\u{202e}txt.exe",
    ] {
        assert!(files::child("/Users/test", s).is_err());
    }
    assert!(files::child("relative", "file").is_err());
    assert!(files::child("/home/../etc", "file").is_err());
    assert_eq!(files::child("/", "été ' & 1").unwrap(), "/été ' & 1");
    assert_eq!(files::windows_name("CON.txt"), "mac-CON.txt");
    assert_eq!(files::windows_name("Documents:été\\a."), "Documents_été_a");
}
const APPLE_SILICON_VM: &str = r#"Mach Virtual Memory Statistics: (page size of 16384 bytes)
Pages free:                                65536.
Pages active:                             512000.
Pages inactive:                           323584.
Pages speculative:                             0.
Pages wired down:                          98304.
Pages purgeable:                           16384.
Pages purged:                           73267573.
File-backed pages:                        557056.
Anonymous pages:                          278528.
Pages stored in compressor:               196608.
Pages occupied by compressor:              49152.
Swapouts:                                 999999.
"#;
#[test]
fn memory_excludes_reclaimable_cache_and_counts_physical_compression() {
    // 16 GiB physical, 15 GiB reported by top. 4 GiB app + 1.5 GiB
    // wired + 0.75 GiB physical compressor space = 6.25 GiB in use.
    let sample = format!("os=26.2\nram=17179869184\nused=15G\n{APPLE_SILICON_VM}");
    let m = serde_json::to_value(monitor::parse(&sample, 0).unwrap()).unwrap();
    assert_eq!(m["used"], 6_710_886_400u64);
    assert_eq!(m["memory"]["apps"], 4_294_967_296u64);
    assert_eq!(m["memory"]["wired"], 1_610_612_736u64);
    assert_eq!(m["memory"]["compressed"], 805_306_368u64);
    assert_eq!(m["memory"]["cached"], 9_395_240_960u64);
    let mut reclaimed = sample
        .replace("557056.", "12345.")
        .replace("196608.", "400000.");
    reclaimed = reclaimed.replace("73267573.", "1.");
    let other = serde_json::to_value(monitor::parse(&reclaimed, 0).unwrap()).unwrap();
    assert_eq!(other["used"], m["used"]);
    assert_ne!(other["memory"]["cached"], m["memory"]["cached"]);
}
#[test]
fn memory_uses_the_macs_page_size_and_does_not_invent_zero() {
    let parse = |vm: &str| {
        let text = format!("os=15.4\nram=8589934592\ncpu=33.3\nused=7G\n{vm}");
        let m = serde_json::to_value(monitor::parse(&text, 0).unwrap()).unwrap();
        assert_eq!(m["cpu"], 33.3);
        m
    };
    let intel = "Mach Virtual Memory Statistics: (page size of 4096 bytes)\r\n\
        Pages purgeable: 0.\r\nPages wired down: 131072.\r\n\
        Anonymous pages: 262144.\r\nPages occupied by compressor: 0.\r\n";
    let measured = parse(intel);
    assert_eq!(measured["used"], 1_610_612_736u64);
    assert_eq!(measured["memory"]["compressed"], 0);
    assert!(measured["memory"]["cached"].is_null());
    for broken in [
        String::new(),
        intel.replace("4096", ""),
        intel.replace("4096", "4097"),
        intel.replace("Pages purgeable", "Pages purged"),
        intel.replace("Anonymous pages", "File-backed pages"),
        intel.replace("occupied", "stored"),
        intel.replace("0.", "-1."),
        intel.replace("131072.", "18446744073709551615."),
        intel.replace("131072.", "1.5."),
        intel.replace("purgeable: 0.", "purgeable: 262145."),
        intel.replace("131072.", "2097152."),
        format!("{intel}Anonymous pages: 1.\n"),
    ] {
        let incomplete = parse(&broken);
        assert!(
            incomplete["used"].is_null() && incomplete["memory"].is_null(),
            "{broken}"
        );
    }
}
#[test]
fn remote_snapshot_requests_a_single_vm_sample() {
    let script = include_str!("mac.sh");
    assert_eq!(script.matches("vm_stat").count(), 1);
    assert!(!script.contains("/^PhysMem:"));
    assert!(!script.contains("used="));
}
#[test]
fn monitoring_preserves_cpu_and_disk_bounds() {
    for (cpu, free) in [("0", "0"), ("17.36", "123456789"), ("100", "500000000000")] {
        let text = format!("os=15.4\ncpu={cpu}\ndisk=500000000000\nfree={free}\n");
        let value = serde_json::to_value(monitor::parse(&text, 0).unwrap()).unwrap();
        assert_eq!(value["cpu"], cpu.parse::<f64>().unwrap());
        assert_eq!(value["disk"], 500_000_000_000u64);
        assert_eq!(value["free"], free.parse::<u64>().unwrap());
    }
    for bad in [
        "cpu=-1\ndisk=0\nfree=0",
        "cpu=100.1\ndisk=123\nfree=124",
        "cpu=inf\ndisk=-1\nfree=0",
        "cpu=?\ndisk=123\nfree=?",
        "free=0",
    ] {
        let text = format!("os=15.4\n{bad}\n");
        let value = serde_json::to_value(monitor::parse(&text, 0).unwrap()).unwrap();
        assert!(value["cpu"].is_null() && value["free"].is_null(), "{bad}");
    }
}
#[test]
fn monitoring_preserves_missing_readings() {
    let m = monitor::parse(
        "os=15.4\ncpu=0.0\nram=8589934592\nused=1.5G\nfree=9\ndisk=8\n",
        12,
    )
    .unwrap();
    let j = serde_json::to_value(m).unwrap();
    assert_eq!(j["cpu"], 0.0);
    assert!(j["used"].is_null());
    assert!(j["free"].is_null());
    let raw = "os=26.2\nram=34359738368\nused=12032M\ncpu=NaN\n";
    let j = serde_json::to_value(monitor::parse(raw, 0).unwrap()).unwrap();
    assert!(j["used"].is_null());
    assert!(j["cpu"].is_null());
    assert!(monitor::parse("welcome\n", 1).is_err());
}
#[tokio::test]
async fn copy_checks_length_and_cancellation() {
    let t = CancellationToken::new();
    let mut into = Vec::<u8>::new();
    assert_eq!(
        files::copy_stream(&mut &b"short"[..], &mut into, 6, &t, &|_| {}).await,
        Err("size")
    );
    t.cancel();
    assert_eq!(
        files::copy_stream(&mut &b"cancel"[..], &mut into, 6, &t, &|_| {}).await,
        Err("cancelled")
    );
    assert_eq!(&into, b"short");
}
#[tokio::test]
async fn refuse_modified_transport() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("modules/remote");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Dendro.WireGuard.exe"), b"invalid").unwrap();
    assert_eq!(tunnel::public(tmp.path(), false).await, Err("module"));
}
/// The fake Mac reports the end of each connection.
async fn closed(mac: &mut (impl AsyncBufReadExt + Unpin)) -> String {
    let mut line = String::new();
    timeout(Duration::from_secs(3), mac.read_line(&mut line))
        .await
        .expect("the Mac still holds the connection")
        .unwrap();
    line
}
#[tokio::test]
#[ignore = "Go loopback fixture compiled by npm run test:remote"]
async fn isolated_tunnel_and_ssh() {
    use std::process::Stdio;
    use tokio::{io::BufReader, process::Command};
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().join("DendroApp");
    let dir = base.join("modules/remote");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Dendro.WireGuard.exe"), crate::modules::WIREGUARD).unwrap();
    assert_eq!(tunnel::public(&base, false).await.unwrap(), None);
    let public = tunnel::public(&base, true).await.unwrap().unwrap();
    assert_eq!(tunnel::public(&base, true).await.unwrap().unwrap(), public);
    let mut peer = Command::new(std::env::var_os("DENDRO_TEST_PEER").unwrap())
        .arg("-test.run=^TestPrivatePeer$")
        .env("DENDRO_TEST_PUBLIC", public)
        .env("DENDRO_TEST_LAN", "1")
        .env("GOMAXPROCS", "2")
        .kill_on_drop(true)
        .creation_flags(0x0800_0000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    let mut mac = BufReader::new(peer.stdout.take().unwrap());
    timeout(Duration::from_secs(8), mac.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    let parts: Vec<&str> = line.split_whitespace().collect();
    assert_eq!(parts.len(), 3, "{line}");
    let mut lan_port = String::new();
    timeout(Duration::from_secs(8), mac.read_line(&mut lan_port))
        .await
        .unwrap()
        .unwrap();
    let port = lan_port.trim().parse::<u16>().unwrap();
    assert_ne!(port, 0);
    set_fixture_port(port);
    let mut p = profile();
    p.endpoint = parts[0].to_owned();
    p.peer = parts[1].to_owned();
    let (proof, none) = handshake(&base, &p, &Transport::default(), None)
        .await
        .unwrap();
    assert!(none.is_none() && !proof.known);
    assert_eq!(proof.fingerprint, parts[2]);
    assert!(matches!(
        handshake(&base, &p, &Transport::default(), Some("changed".into())).await,
        Err("changed")
    ));
    std::fs::write(p.pin_path(&base), &proof.fingerprint).unwrap();
    // The Mac must see each refused handshake end too.
    for _ in 0..2 {
        assert_eq!(closed(&mut mac).await, "closed\n");
    }
    // The Mac falls asleep during the key exchange, then the user cancels.
    let mut asleep = p.clone();
    asleep.port = 23;
    let busy = || {
        std::fs::OpenOptions::new()
            .write(true)
            .open(dir.join("Dendro.WireGuard.exe"))
            .is_err()
    };
    let attempt = timeout(Duration::from_millis(700), async {
        let answer = handshake(&base, &asleep, &Transport::default(), None).await;
        panic!("the silent Mac answered: {:?}", answer.err());
    });
    let mut running = false;
    tokio::select! {
        biased;
        _=async{loop{running|=busy();tokio::time::sleep(Duration::from_millis(20)).await;}}=>{},
        _=attempt=>{},
    }
    assert!(running);
    for _ in 0..20 {
        if !busy() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!busy(), "the worker survives a cancelled attempt");
    let fingerprint = proof.fingerprint;
    let (checked, client) = handshake(&base, &p, &Transport::default(), Some(fingerprint.clone()))
        .await
        .unwrap();
    assert!(checked.known);
    let mut client = client.unwrap();
    authenticate(
        &mut client.0,
        "fixture",
        Zeroizing::new("testing-only".into()),
        false,
    )
    .await
    .unwrap();
    let s = Session::new(client, p, fingerprint.clone(), Transport::default());
    power::check_fixture(&s).await;
    let tab = s.open_shell(91, 24).await.unwrap();
    let data = "Été, 42 !\r\n";
    s.write_shell(tab, data.into()).await.unwrap();
    let mut read = Vec::new();
    while read.len() < data.len() {
        let text = timeout(Duration::from_secs(5), s.read_shell(tab))
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        read.extend(STANDARD.decode(text).unwrap());
    }
    assert_eq!(read, data.as_bytes());
    s.close_shell(tab).await.unwrap();
    assert_eq!(s.read_shell(tab).await, Err("closed"));
    // A passive request can use the cache. Timed and manual refreshes
    // must go through SSH even with a one-second-old sample.
    *s.monitor.lock().await = Some((
        std::time::Instant::now() - Duration::from_secs(1),
        monitor::parse("os=1.0", 0).unwrap(),
    ));
    let cached = serde_json::to_value(s.metrics(false).await.unwrap()).unwrap();
    assert_eq!(cached["os"], "1.0");
    let metrics = serde_json::to_value(s.metrics(true).await.unwrap()).unwrap();
    assert_eq!(metrics["used"], 1610612736u64);
    assert_eq!(metrics["memory"]["apps"], 1073741824u64);
    assert_eq!(metrics["memory"]["wired"], 536870912u64);
    assert_eq!(metrics["memory"]["compressed"], 0);
    assert_eq!(metrics["cpu"], 23.5);
    assert_eq!(metrics["disk"], 100000);
    assert_eq!(metrics["free"], 20000);
    let home = s.list("").await.unwrap().home;
    s.change(&home, "mkdir", "Données", "").await.unwrap();
    let folder = files::child(&home, "Données").unwrap();
    let local = temp.path().join("Essai été.txt");
    let bytes = (0..1_048_581).map(|i| (i % 251) as u8).collect::<Vec<_>>();
    std::fs::write(&local, &bytes).unwrap();
    let fs = s.files().await.unwrap();
    // The update button follows the guard, even when the transfer fails.
    let seen = Mutex::new(Vec::new());
    let note = || locked(&seen).push(locked(&s.transfer).is_some());
    let (guard, _) = files::Transfer::start(&s, note).unwrap();
    assert!(matches!(files::Transfer::start(&s, note), Err("busy")));
    drop(guard);
    assert_eq!(*locked(&seen), [true, false]);
    let lost = CancellationToken::new();
    lost.cancel();
    assert_eq!(
        files::chosen(
            std::future::pending::<Option<()>>(),
            &lost,
            std::future::pending()
        )
        .await,
        Err("cancelled")
    );
    assert_eq!(
        files::chosen(
            std::future::pending::<Option<()>>(),
            &CancellationToken::new(),
            async {}
        )
        .await,
        Err("offline")
    );
    let cancel = CancellationToken::new();
    files::upload(fs, &folder, &local, &cancel, &|_, _| {})
        .await
        .unwrap();
    assert_eq!(
        files::upload(fs, &folder, &local, &cancel, &|_, _| {}).await,
        Err("exists")
    );
    let list = s.list(&folder).await.unwrap();
    assert_eq!(list.directory, folder);
    assert_eq!(list.entries[0].name, "Essai été.txt");
    s.change(&folder, "rename", "Essai été.txt", "suite.bin")
        .await
        .unwrap();
    let dest = temp.path().join("local.bin");
    files::download(fs, &folder, "suite.bin", &dest, &cancel, &|_, _| {})
        .await
        .unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), bytes);
    assert_eq!(
        files::download(fs, &folder, "suite.bin", &dest, &cancel, &|_, _| {}).await,
        Err("exists")
    );
    assert!(s.change(&folder, "delete", "suite.bin", "").await.is_err());
    s.change(&folder, "delete", "suite.bin", "suite.bin")
        .await
        .unwrap();
    assert!(s.list(&folder).await.unwrap().entries.is_empty());
    s.change(&home, "delete", "Données", "Données")
        .await
        .unwrap();
    // A real Ed25519 login through the private transport, with no password retained.
    s.profile.save(&base).unwrap();
    assert!(matches!(
        quick_login(&base, &s.profile).await,
        Err("unpaired")
    ));
    quick::configure(&base, &s, true).await.unwrap();
    quick::configure(&base, &s, true).await.unwrap();
    assert!(quick::ready(&base, &s.profile));
    let mut other = s.profile.clone();
    other.user = "another".into();
    assert!(!quick::ready(&base, &other));
    assert!(matches!(quick_login(&base, &other).await, Err("unpaired")));
    // A shell is still open, as when the app quits during a command.
    s.open_shell(80, 24).await.unwrap();
    s.end().await;
    assert_eq!(closed(&mut mac).await, "closed\n");
    // The worker has left: its file can be replaced by an update.
    assert!(!busy());
    let first = quick_login(&base, &s.profile).await.unwrap();
    assert_ne!(s.id, first.id);
    first.worker.stop().await;
    timeout(Duration::from_secs(3), async {
        while !first.ssh.is_closed() {
            tokio::time::sleep(Duration::from_millis(25)).await
        }
    })
    .await
    .unwrap();
    let resumed = quick_login(&base, &s.profile).await.unwrap();
    assert_ne!(first.id, resumed.id);
    assert!(locked(&resumed.shells).is_empty() && locked(&resumed.transfer).is_none());
    resumed.metrics(false).await.unwrap();
    let encrypted = std::fs::read_dir(base.join("remote"))
        .unwrap()
        .flatten()
        .find(|f| f.file_name().to_string_lossy().starts_with("quick-"))
        .unwrap()
        .path();
    let backup = std::fs::read(&encrypted).unwrap();
    quick::configure(&base, &resumed, false).await.unwrap();
    assert!(!encrypted.exists() && !quick::ready(&base, &s.profile));
    resumed.end().await;
    assert!(matches!(
        quick_login(&base, &s.profile).await,
        Err("unpaired")
    ));
    // Even restoring an old local file cannot restore authorization on the Mac.
    std::fs::write(&encrypted, backup).unwrap();
    assert!(matches!(
        quick_login(&base, &s.profile).await,
        Err("denied")
    ));
    // A separate data directory has no WireGuard binary or VPN key. The only
    // identity the local suggestion can trust is the one behind the tunnel.
    let isolated = temp.path().join("direct");
    let mut saved = s.profile.clone();
    saved.endpoint = "dendro-qa.local:51820".into();
    saved.port = port;
    saved.save(&isolated).unwrap();
    let pin = saved.pin_path(&isolated);
    std::fs::write(&pin, format!("SHA256:{}", "X".repeat(43))).unwrap();
    let local = local::suggestion(&isolated).unwrap().unwrap().0;
    assert!(matches!(
        handshake(&isolated, &local, &Transport::default(), None).await,
        Err("changed")
    ));
    std::fs::write(&pin, &fingerprint).unwrap();
    let (checked, probe) = handshake(&isolated, &local, &Transport::default(), None)
        .await
        .unwrap();
    assert!(checked.known && probe.is_none());
    assert_eq!(checked.fingerprint, fingerprint);
    assert!(matches!(
        handshake(&isolated, &local, &Transport::new("not-empty", ""), None).await,
        Err("profile")
    ));
    assert!(matches!(
        handshake(
            &isolated,
            &local,
            &Transport::default(),
            Some("wrong".into())
        )
        .await,
        Err("changed")
    ));
    let (_, direct) = handshake(
        &isolated,
        &local,
        &Transport::default(),
        Some(fingerprint.clone()),
    )
    .await
    .unwrap();
    let mut client = direct.unwrap();
    assert_eq!(
        client.1.source(),
        Some(std::net::Ipv4Addr::new(192, 168, 9, 7))
    );
    authenticate(
        &mut client.0,
        "fixture",
        Zeroizing::new("testing-only".into()),
        false,
    )
    .await
    .unwrap();
    std::fs::write(local.pin_path(&isolated), &fingerprint).unwrap();
    let session = Session::new(
        client,
        local.clone(),
        fingerprint.clone(),
        Transport::default(),
    );
    quick::configure(&isolated, &session, true).await.unwrap();
    assert!(quick::ready(&isolated, &local) && !quick::ready(&isolated, &saved));
    let tab = session.open_shell(91, 24).await.unwrap();
    session.write_shell(tab, "Hello LAN".into()).await.unwrap();
    let line = timeout(Duration::from_secs(3), session.read_shell(tab))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(STANDARD.decode(line).unwrap(), b"Hello LAN");
    let home = session.list("").await.unwrap().home;
    let fs = session.files().await.unwrap();
    let sample = temp.path().join("direct.txt");
    std::fs::write(&sample, b"SFTP over direct SSH").unwrap();
    files::upload(fs, &home, &sample, &cancel, &|_, _| {})
        .await
        .unwrap();
    let copy = temp.path().join("returned.txt");
    files::download(fs, &home, "direct.txt", &copy, &cancel, &|_, _| {})
        .await
        .unwrap();
    assert_eq!(std::fs::read(copy).unwrap(), b"SFTP over direct SSH");
    session.end().await;
    std::fs::write(&pin, format!("SHA256:{}", "Y".repeat(43))).unwrap();
    assert!(matches!(
        quick_login(&isolated, &local).await,
        Err("changed")
    ));
    std::fs::write(&pin, &fingerprint).unwrap();
    let direct = quick_login(&isolated, &local).await.unwrap();
    power::check_fixture(&direct).await;
    let local_stats = serde_json::to_value(direct.metrics(true).await.unwrap()).unwrap();
    for field in ["cpu", "disk", "free", "used"] {
        assert_eq!(local_stats[field], metrics[field]);
    }
    assert_eq!(local_stats["memory"], metrics["memory"]);
    quick::configure(&isolated, &direct, false).await.unwrap();
    direct.end().await;
    assert!(matches!(
        quick_login(&isolated, &local).await,
        Err("unpaired")
    ));
    assert!(!isolated.join("remote/wireguard.key.dpapi").exists());
    assert_eq!(
        Profile::load(&isolated, Mode::Wireguard).unwrap(),
        Some(saved)
    );
    assert!(!busy());
    set_fixture_port(0);
    // The app quits during an attempt, and the Mac is gone.
    let attempt = handshake(&base, &s.profile, &Transport::default(), Some(fingerprint))
        .await
        .unwrap();
    peer.kill().await.ok();
    drop(attempt);
    assert!(busy());
    let start = std::time::Instant::now();
    tunnel_end(None).await;
    assert!(!busy() && start.elapsed() < Duration::from_secs(3));
}
#[test]
fn embedded_transport_carries_the_product_and_version_required_by_signing() {
    let has = |key: &str, value: &str| {
        let wide = |s: &str| {
            s.encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<u8>>()
        };
        let mut entry = wide(key);
        // The value starts on a 32-bit boundary, after a 6-byte header and the key.
        if (6 + entry.len()) % 4 != 0 {
            entry.extend([0, 0]);
        }
        entry.extend(wide(value));
        crate::modules::WIREGUARD
            .windows(entry.len())
            .any(|w| w == entry)
    };
    assert!(has("ProductName", "Dendro App"));
    assert!(has("ProductVersion", env!("CARGO_PKG_VERSION")));
}
