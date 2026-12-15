use super::*;
use crate::execution::contract::DependencyCacheEcosystemV1;
use crate::harness::{DependencyKind, DependencyRequest, PackageEcosystem};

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

fn automatic_request() -> DependencyRequest {
    let mut request = request("request-automatic", "task-1");
    request.need.command = "cargo fetch --locked --offline".into();
    request.need.lockfile_identity = Some(format!("sha256:{}", "a".repeat(64)));
    request.decision = DependencyDecision::AutoAuthorize;
    request.preparation = Some(crate::harness::DependencyPreparationTelemetry {
        status: Some(DependencyPreparationStatus::AlreadyAvailable),
        authorization_source: Some(DependencyAuthorizationSource::Automatic),
        ..Default::default()
    });
    request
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
    assert!(is_reuse_command(
        "cargo +1.98.1 clippy --locked --offline --all-targets -- -D warnings"
    ));
    assert!(is_reuse_command(
        "cargo +1.98.1 clippy --locked --all-targets --offline -- -D warnings"
    ));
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
fn manifest_approval_requires_exact_lowercase_sha256_shape() {
    assert!(valid_manifest_approval(&"a".repeat(64)));
    assert!(!valid_manifest_approval(&"A".repeat(64)));
    assert!(!valid_manifest_approval(&"a".repeat(63)));
    assert!(!valid_manifest_approval(&format!("{}g", "a".repeat(63))));
}

#[test]
fn manifest_approval_requires_both_existing_task_and_request_selectors() {
    let digest = "a".repeat(64);
    assert!(validate_automatic_selection(Some("request-1"), Some("task-1"), Some(&digest)).is_ok());
    assert!(validate_automatic_selection(None, Some("task-1"), Some(&digest)).is_err());
    assert!(validate_automatic_selection(Some("request-1"), None, Some(&digest)).is_err());
    assert!(validate_automatic_selection(Some(""), Some("task-1"), Some(&digest)).is_err());
    assert!(validate_automatic_selection(None, None, None).is_ok());
}

#[test]
fn automatic_reuse_requires_broker_policy_and_matching_provenance() {
    let mut request = automatic_request();
    assert!(automatic_restore_is_approved(&request));

    request.decision = DependencyDecision::UserAuthorizeForTask;
    assert!(!automatic_restore_is_approved(&request));
    request = automatic_request();
    request.preparation.as_mut().unwrap().authorization_source =
        Some(DependencyAuthorizationSource::User);
    assert!(!automatic_restore_is_approved(&request));
    request = automatic_request();
    request.preparation.as_mut().unwrap().status = Some(DependencyPreparationStatus::Denied);
    assert!(!automatic_restore_is_approved(&request));
    request = automatic_request();
    request.status = DependencyRequestStatus::Failed;
    assert!(!automatic_restore_is_approved(&request));
    request = automatic_request();
    request
        .need
        .introduced_packages
        .push(crate::harness::DependencyPackageIdentity {
            package: "new-package".into(),
            version: "1.0.0".into(),
            source: "https://registry.example.invalid/new-package".into(),
            integrity: "sha256:deadbeef".into(),
        });
    assert!(!automatic_restore_is_approved(&request));
    request = automatic_request();
    request.need.command = "cargo fetch --locked --target-dir=/tmp/example".into();
    assert!(!automatic_restore_is_approved(&request));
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
