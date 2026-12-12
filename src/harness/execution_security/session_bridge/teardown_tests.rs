use super::*;
use sha2::Digest;

#[cfg(unix)]
#[test]
fn drop_joins_after_in_flight_reference_check_hits_lock_timeout() {
    // Production boundary: SessionBridge teardown while a real reference request waits
    // on the cross-process selection lock. A unit lock test cannot prove Drop joins the
    // worker. Fake backend, Unix socket, and private temp store only; no Docker, SSH, or
    // provider; low setup cost.
    let session = Arc::new(crate::execution::session::telemetry_test_session());
    let workspace = session.workspace().clone();
    let project_id = workspace.project_id.parse::<uuid::Uuid>().unwrap();
    let store_root = tempfile::tempdir().unwrap();
    let store = crate::artifacts::planning_store::PlanningStore::new(
        project_id,
        store_root.path(),
        crate::artifacts::planning_store::StoreMode::ManagedLocal,
    );
    let binding = crate::artifacts::reference_selection::PlannerReferenceBinding {
        project_id,
        workspace_id: format!(
            "{}:{}:{}",
            workspace.project_id, workspace.task_id, workspace.source_sha
        ),
        task_id: workspace.task_id.clone(),
        feature_uid: "feature-uid-synthetic".into(),
        feature_id: "feature-synthetic".into(),
        spec_revision: "sha256:synthetic-spec".into(),
        plan_revision: None,
    };
    store
        .atomic_write("planning/imports/reference.md", b"synthetic reference")
        .unwrap();
    crate::artifacts::reference_selection::select(
        &store,
        "planning/imports/reference.md",
        binding.clone(),
        &store.revision().unwrap(),
    )
    .unwrap();
    let lease = crate::artifacts::reference_selection::prepare_lease(&store, &binding)
        .unwrap()
        .unwrap();

    let scratch = tempfile::tempdir().unwrap();
    let bridge = SessionBridge::start(
        scratch.path(),
        session,
        workspace.task_id.clone(),
        "implementation".into(),
        Arc::new(AtomicBool::new(false)),
        None,
        Some(Arc::new(lease)),
    )
    .unwrap();
    let transaction_root = crate::persistence::state_root().join("planning-transactions");
    let identity = std::fs::canonicalize(&store.root)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let lock_path = transaction_root.join(format!(
        "koolade-planning-store-lock-{:x}.lock",
        sha2::Sha256::digest(identity.as_bytes())
    ));
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .unwrap();
    fs2::FileExt::lock_exclusive(&lock).unwrap();

    let config_path = scratch.path().join("server.json");
    let bridge_binding = bridge.binding.clone();
    let planner_binding = bridge.planner_reference().unwrap().binding.clone();
    let client = std::thread::spawn(move || {
        request_planner_reference(&config_path, &bridge_binding, &planner_binding, 0)
    });
    std::thread::sleep(Duration::from_millis(100));
    let start = std::time::Instant::now();
    drop(bridge);
    assert!(start.elapsed() >= Duration::from_millis(50));
    assert!(start.elapsed() < Duration::from_secs(2));
    drop(lock);
    assert!(client.join().unwrap().is_err());
}
