use super::*;

#[test]
fn no_reconnect_for_wrong_machine_stale_or_future_ticket() {
    let t = Resume {
        device: device("pin", "a"),
        version: "1.21.0".into(),
        time: 150,
    };
    assert!(t.valid("1.21.0", 152));
    assert!(!t.valid("1.21.1", 152));
    assert!(!t.valid("1.21.0", 149));
    assert!(!t.valid("1.21.0", 330));
    assert_ne!(t.device, device("pin", "b"));
    assert_ne!(t.device, device("other", "a"));
}
#[test]
fn changed_snapshot_cannot_be_built_with_an_old_approval() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("source");
    fs::write(&file, b"snapshot").unwrap();
    let files = project::files(temp.path()).unwrap();
    let digest = sha(&serde_json::to_vec(&files).unwrap());
    let snap = Arc::new(project::Snapshot {
        files,
        digest: digest.clone(),
        version: "1.0.0".into(),
        next: "1.0.1".into(),
        temp,
    });
    let job = Job {
        source: Some(snap.clone()),
        status: DevStatus {
            digest: Some(digest.clone()),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(job.approval("different").is_err());
    assert!(job.approval(&digest).is_ok());
    fs::write(file, b"changed").unwrap();
    let cfg = Config {
        device: String::new(),
        tools: PathBuf::new(),
        rust: PathBuf::new(),
        reference: PathBuf::new(),
        sign_tool: PathBuf::new(),
        enabled: true,
    };
    assert_eq!(
        runner::run(
            snap.temp.path(),
            &cfg,
            &snap,
            "1.0.0",
            &tokio_util::sync::CancellationToken::new(),
            |_, _| panic!()
        )
        .unwrap_err(),
        STALE
    );
}

#[test]
fn busy_job_cannot_be_replaced_and_cannot_follow_a_different_identity() {
    let d = tempfile::tempdir().unwrap();
    let cfg = Config {
        device: "new".into(),
        tools: PathBuf::new(),
        rust: PathBuf::new(),
        reference: PathBuf::new(),
        sign_tool: PathBuf::new(),
        enabled: true,
    };
    let mut job = Job::default();
    for phase in ["fetching", "building", "installing"] {
        job.status.phase = phase;
        assert!(job.available().is_err());
        assert!(job.bind(d.path(), &cfg).is_err());
    }
    job.status.phase = "ready";
    job.bind(d.path(), &cfg).unwrap();
    assert_eq!(job.status.phase, "idle");
    assert!(job.status.digest.is_none());
}
