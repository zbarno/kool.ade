use super::*;

pub(crate) fn verification_checkpoint_test_session()
-> (ExecutionSession, Arc<std::sync::atomic::AtomicUsize>) {
    let backend = super::backend();
    let calls = backend.exec_calls.clone();
    let workspace = WorkspaceRef {
        project_id: "00000000-0000-4000-8000-000000000001".into(),
        task_id: "00000000-0000-4000-8000-000000000002".into(),
        source_sha: "a".repeat(40),
    };
    let session = ExecutionSession::new(
        backend,
        workspace,
        ExecutionTarget::local(),
        ExecutionModeV1::Verification,
        format!("sha256:{}", "b".repeat(64)),
        ResourceBudgetV1 {
            cpu_millis: 4_000,
            memory_bytes: 4 * 1024 * 1024 * 1024,
            process_count: 256,
            temporary_disk_bytes: 4 * 1024 * 1024 * 1024,
            output_bytes: 8 * 1024 * 1024,
        },
    )
    .unwrap();
    (session, calls)
}
