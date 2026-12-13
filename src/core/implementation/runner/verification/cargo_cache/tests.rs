use super::*;

fn request(id: &str, task_id: &str) -> DependencyRequest {
    DependencyRequest {
        id: id.into(),
        task_id: task_id.into(),
        need: crate::harness::DependencyNeed {
            ecosystem: PackageEcosystem::Cargo,
            package: None,
            version: None,
            source: None,
            command: "cargo test --locked".into(),
            reason: "verification".into(),
            kind: DependencyKind::ExistingRestore,
            lockfile_identity: Some("lock-identity".into()),
            introduced_packages: Vec::new(),
        },
        category: Default::default(),
        decision: DependencyDecision::UserAuthorizeForTask,
        rationale: String::new(),
        risk: String::new(),
        status: DependencyRequestStatus::Prepared,
        preparation: None,
    }
}

#[test]
fn absent_selection_keeps_existing_behavior() {
    assert!(
        selected_request(&[request("request-1", "task-1")], None)
            .unwrap()
            .is_none()
    );
}

#[cfg(unix)]
#[test]
fn non_unicode_selection_is_rejected_without_disclosing_its_value() {
    use std::os::unix::ffi::OsStringExt;

    let invalid = std::ffi::OsString::from_vec(vec![b's', b'e', 0xff]);
    let error = unicode_selection(Some(invalid), "request ID").unwrap_err();
    assert_eq!(
        error.to_string(),
        "Selected Cargo cache request ID is not valid Unicode"
    );
}

#[test]
fn command_match_is_exact() {
    assert!(is_reuse_command("cargo +1.98.1 test --locked --doc"));
    assert!(!is_reuse_command(" cargo +1.98.1 test --locked --doc"));
    assert!(!is_reuse_command("cargo +1.98.1 test --locked --doc\n"));
}

#[test]
fn selection_requires_one_exact_existing_request_id() {
    let requests = [request("request-1", "task-1")];
    assert_eq!(
        selected_request(&requests, Some("request-1"))
            .unwrap()
            .unwrap()
            .task_id,
        "task-1"
    );
    assert!(selected_request(&requests, Some("request-2")).is_err());
    assert!(
        selected_request(
            &[requests[0].clone(), requests[0].clone()],
            Some("request-1")
        )
        .is_err()
    );
}

#[test]
fn selection_for_another_task_is_out_of_scope() {
    assert!(selection_is_out_of_scope(Some("task-2"), "task-1"));
    assert!(!selection_is_out_of_scope(Some("task-1"), "task-1"));
    assert!(!selection_is_out_of_scope(None, "task-1"));
}

#[test]
fn selected_task_must_match_request_task() {
    let request = request("request-1", "task-1");
    assert!(selection_matches_task(Some("task-1"), "task-1"));
    assert!(!selection_matches_task(Some("task-2"), "task-1"));
    assert!(!selection_matches_task(None, "task-1"));
    assert!(request_matches_identity(
        &request,
        "task-1",
        "lock-identity"
    ));
    assert!(!request_matches_identity(
        &request,
        "task-2",
        "lock-identity"
    ));
}

#[test]
fn cache_reference_matches_architecture_and_task_project_scope() {
    let reference = crate::execution::contract::DependencyCacheRefV1 {
        ecosystem: DependencyCacheEcosystemV1::Cargo,
        task_id: "task-1".into(),
        project_id: "project-1".into(),
        target_id: "local".into(),
        target_arch: "amd64".into(),
        resolved_integrity: "lock-identity".into(),
        manifest_sha256: "a".repeat(64),
        size_bytes: 1,
    };
    let matches = |arch, task, project| {
        cache_reference_matches(&reference, task, project, arch, "lock-identity")
    };
    assert!(matches("amd64", "task-1", "project-1"));
    assert!(!matches("arm64", "task-1", "project-1"));
    assert!(!matches("amd64", "task-2", "project-1"));
    assert!(!matches("amd64", "task-1", "project-2"));
}

#[test]
fn selected_request_identity_is_bound_to_task_and_lockfile() {
    let mut request = request("request-1", "task-1");
    assert!(request_matches_identity(
        &request,
        "task-1",
        "lock-identity"
    ));
    assert!(!request_matches_identity(
        &request,
        "task-other",
        "lock-identity"
    ));
    assert!(!request_matches_identity(
        &request,
        "task-1",
        "current-lock-identity"
    ));
    request.need.ecosystem = PackageEcosystem::Npm;
    assert!(!request_matches_identity(
        &request,
        "task-1",
        "lock-identity"
    ));
}

#[test]
fn later_matching_denial_blocks_an_earlier_authorized_snapshot() {
    let mut earlier = request("request-authorized", "task-1");
    let mut denied = request("request-denied", "task-1");
    denied.status = DependencyRequestStatus::Denied;
    assert!(later_matching_denial_blocks(
        &[earlier.clone(), denied.clone()],
        0,
        "task-1",
        "lock-identity"
    ));

    denied.need.lockfile_identity = Some("different-lock".into());
    assert!(!later_matching_denial_blocks(
        &[earlier.clone(), denied],
        0,
        "task-1",
        "lock-identity"
    ));

    earlier.status = DependencyRequestStatus::Denied;
    assert!(!later_matching_denial_blocks(
        &[earlier],
        0,
        "task-1",
        "lock-identity"
    ));
}
