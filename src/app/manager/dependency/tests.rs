use super::*;
use crate::harness::{
    DependencyFailureCategory, DependencyKind, DependencyNeed, DependencyPackageIdentity,
    DependencyRequestStatus, PackageEcosystem,
};

fn request(kind: DependencyKind, lockfile_identity: Option<&str>) -> DependencyRequest {
    DependencyRequest {
        id: "request-1".into(),
        task_id: "TASK-1".into(),
        need: DependencyNeed {
            ecosystem: PackageEcosystem::Cargo,
            package: None,
            version: None,
            source: None,
            command: "cargo fetch --locked".into(),
            reason: "Restore task dependencies".into(),
            kind,
            lockfile_identity: lockfile_identity.map(str::to_owned),
            introduced_packages: Vec::new(),
        },
        category: DependencyFailureCategory::DependencyRestoreRequired,
        decision: crate::harness::DependencyDecision::RequiresUserAuthorization,
        rationale: "Needs review".into(),
        risk: "Package sources".into(),
        status: DependencyRequestStatus::Pending,
        preparation: None,
    }
}

fn valid_lockfile_identity() -> String {
    format!("sha256:{}", "a".repeat(64))
}

#[test]
fn manager_prompt_includes_empty_introduced_packages_for_bound_existing_restore() {
    let lockfile_identity = valid_lockfile_identity();
    let request = request(DependencyKind::ExistingRestore, Some(&lockfile_identity));

    let value: serde_json::Value = serde_json::from_str(&manager_request_json(&request)).unwrap();
    assert_eq!(value["need"]["introducedPackages"], serde_json::json!([]));
    assert!(
        serde_json::to_value(&request).unwrap()["need"]
            .get("introducedPackages")
            .is_none()
    );
    let prompt = prompt("001-task", "Restore dependencies", &request);
    assert!(prompt.contains("no package identities were introduced"));
    assert!(prompt.contains("not unverified evidence and not automatic approval"));
}

#[test]
fn manager_prompt_preserves_nonempty_introduced_packages() {
    let lockfile_identity = valid_lockfile_identity();
    let mut request = request(DependencyKind::ExistingRestore, Some(&lockfile_identity));
    request
        .need
        .introduced_packages
        .push(DependencyPackageIdentity {
            package: "serde".into(),
            version: "1.0.0".into(),
            source: "registry+https://github.com/rust-lang/crates.io-index".into(),
            integrity: format!("sha256:{}", "b".repeat(64)),
        });

    let value: serde_json::Value = serde_json::from_str(&manager_request_json(&request)).unwrap();
    assert_eq!(value["need"]["introducedPackages"][0]["package"], "serde");
    assert!(
        !prompt("001-task", "Restore dependencies", &request)
            .contains("introducedPackages is explicitly empty")
    );
}

#[test]
fn manager_prompt_does_not_synthesize_empty_packages_without_lock_bound_existing_restore() {
    for request in [
        request(DependencyKind::ExistingRestore, None),
        request(
            DependencyKind::NewProjectDependency,
            Some(&valid_lockfile_identity()),
        ),
    ] {
        let value: serde_json::Value =
            serde_json::from_str(&manager_request_json(&request)).unwrap();
        assert!(value["need"].get("introducedPackages").is_none());
        assert!(
            !prompt("001-task", "Restore dependencies", &request)
                .contains("introducedPackages is explicitly empty")
        );
    }
}

#[test]
fn manager_prompt_does_not_claim_empty_packages_for_malformed_lockfile_identity() {
    let malformed_identities = [
        "sha256:short".to_owned(),
        format!("sha256:{}", "g".repeat(64)),
        format!("sha256:{}x", "a".repeat(64)),
        format!("sha256:{}", "a".repeat(63)),
        format!("SHA256:{}", "a".repeat(64)),
    ];
    for identity in &malformed_identities {
        let request = request(DependencyKind::ExistingRestore, Some(identity));
        let value: serde_json::Value =
            serde_json::from_str(&manager_request_json(&request)).unwrap();
        assert!(value["need"].get("introducedPackages").is_none());
        assert!(
            !prompt("001-task", "Restore dependencies", &request)
                .contains("introducedPackages is explicitly empty"),
            "unexpected empty-baseline claim for {identity}"
        );
    }
}
