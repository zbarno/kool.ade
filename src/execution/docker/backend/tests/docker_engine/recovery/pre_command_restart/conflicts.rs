use super::*;

/// Production boundary: a same-task orphan from the other execution mode must
/// fail closed before container adoption. The test verifies the durable record
/// stays pending for the general recovery worker. Unit tests cannot prove the
/// real daemon boundary. Requires native Linux Docker and the locked image
/// cached or pullable; moderate setup cost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_shot_session_rejects_same_task_orphan_from_another_mode() {
    if std::env::var(OPT_IN).ok().as_deref() != Some("1") {
        eprintln!("skipping Docker Engine integration; set {OPT_IN}=1 to opt in");
        return;
    }
    if !cfg!(target_os = "linux") {
        panic!("{OPT_IN}=1 currently requires a native Linux Docker Engine");
    }

    let fixture = Fixture::new();
    let workspace = workspace();
    let owner_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let (backend, _) = backend_with_owner(&fixture, workspace.clone(), owner_id.clone());
    let request = request(workspace.clone(), "sleep 30");
    let cleanup = container_cleanup(&request);
    let (_lease, _) = prepare_and_start(&backend, &request).await;
    drop(backend);

    let (one_shot, _) = backend_with_owner_and_recovery_scope(
        &fixture,
        workspace.clone(),
        owner_id,
        Some((
            workspace.clone(),
            crate::execution::contract::ExecutionModeV1::Verification,
        )),
    );
    let error = one_shot
        .probe(&crate::execution::contract::ExecutionTarget::local())
        .await
        .expect_err("opposite-mode orphan must not be adopted by a one-shot session");
    assert!(error.message.contains("conflicting execution"));
    let record =
        crate::persistence::execution_records::load(&workspace.task_id, &request.execution_id)
            .unwrap()
            .unwrap();
    assert_eq!(
        record.state,
        crate::persistence::execution_records::ExecutionRecordStateV1::Running
    );
    assert_eq!(
        record.cleanup,
        crate::persistence::execution_records::ExecutionCleanupStateV1::Pending
    );
    drop(one_shot);
    drop(cleanup);
}
