use super::*;

#[test]
fn persistent_runtime_is_retained_until_stopped_and_keeps_bounded_startup_logs() {
    let backend = backend();
    let session = session(backend.clone());
    let (output, process) = session
        .start_runtime_process("echo readiness passed", std::time::Duration::from_secs(2))
        .unwrap();

    assert_eq!(output.stdout, "hello\n");
    let process = process.expect("successful startup returns a process handle");
    assert!(process.is_active());
    assert!(process.logs().len() <= 1024 * 1024);
    assert!(!backend.released.load(Ordering::Acquire));

    process.stop().unwrap();
    assert!(!process.is_active());
    assert!(backend.released.load(Ordering::Acquire));
    assert!(backend.workspace_released.load(Ordering::Acquire));
}

#[test]
fn cancelling_the_session_releases_retained_runtime_processes() {
    let backend = backend();
    let session = session(backend.clone());
    let (_, process) = session
        .start_runtime_process("echo readiness passed", std::time::Duration::from_secs(2))
        .unwrap();
    drop(process);
    assert!(!backend.released.load(Ordering::Acquire));

    session.cancel().unwrap();
    assert!(backend.released.load(Ordering::Acquire));
    assert!(backend.workspace_released.load(Ordering::Acquire));
}

#[test]
fn dropping_the_session_releases_retained_runtime_processes() {
    let backend = backend();
    let session = session(backend.clone());
    let (_, process) = session
        .start_runtime_process("echo readiness passed", std::time::Duration::from_secs(2))
        .unwrap();
    drop(process);

    drop(session);
    assert!(backend.released.load(Ordering::Acquire));
    assert!(backend.workspace_released.load(Ordering::Acquire));
}

#[test]
fn persistent_start_does_not_retry_approved_recipe_without_store_revalidation() {
    let backend = backend();
    *backend.start_error.lock().unwrap() = Some(ExecutionError::new(
        ExecutionErrorKind::EnvironmentUnavailable,
        crate::execution::errors::LOCAL_START_CAPACITY_REJECTION,
        true,
    ));
    let mut session = session(backend.clone());
    session.mode = crate::execution::contract::ExecutionModeV1::Verification;
    let script = "npm run start";
    let policy = ExecutionPolicyV1::for_scoped_runtime_launcher(
        session.resources.clone(),
        ".".into(),
        "user-approval:test-receipt".into(),
        script,
    )
    .unwrap();
    let request = session
        .request(RequestParameters {
            argv: vec!["sh".into(), "-s".into()],
            stdin: Some(script.into()),
            working_directory_relative: ".".into(),
            environment_allowlist: Default::default(),
            timeout: std::time::Duration::from_secs(2),
            request_sequence: 1,
            cancellation_generation: 1,
            policy_override: Some(policy),
            artifact_paths: Vec::new(),
        })
        .unwrap();

    let result = session
        .runtime
        .block_on(session.run_persistent_request(request));

    let error = result.expect_err("capacity rejection is returned");
    assert_eq!(
        error.message,
        crate::execution::errors::LOCAL_START_CAPACITY_REJECTION
    );
    assert_eq!(backend.start_calls.load(Ordering::SeqCst), 1);
}
