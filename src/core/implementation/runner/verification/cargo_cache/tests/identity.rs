use super::*;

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
fn automatic_manifest_approval_matches_only_the_exact_reference_digest() {
    let reference = crate::execution::contract::DependencyCacheRefV1 {
        ecosystem: DependencyCacheEcosystemV1::Cargo,
        task_id: "task-1".into(),
        project_id: "project-1".into(),
        target_id: "local".into(),
        target_arch: "amd64".into(),
        resolved_integrity: "lock-identity".into(),
        manifest_sha256: "b".repeat(64),
        size_bytes: 1,
    };
    assert!(manifest_matches_reference(&reference, &"b".repeat(64)));
    assert!(!manifest_matches_reference(&reference, &"c".repeat(64)));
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
