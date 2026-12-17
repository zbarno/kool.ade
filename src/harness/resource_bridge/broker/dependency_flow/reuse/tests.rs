use super::*;
use crate::harness::{
    DependencyAuthorizationSource, DependencyDecision, DependencyFailureCategory, DependencyKind,
    DependencyPreparationTelemetry,
};

fn need() -> DependencyNeed {
    DependencyNeed {
        ecosystem: PackageEcosystem::Cargo,
        package: None,
        version: None,
        source: Some("https://index.crates.io".into()),
        command: "cargo fetch --locked --offline".into(),
        reason: "Restore locked dependencies".into(),
        kind: DependencyKind::ExistingRestore,
        lockfile_identity: Some(format!("sha256:{}", "a".repeat(64))),
        introduced_packages: Vec::new(),
    }
}

fn reference() -> crate::execution::contract::DependencyCacheRefV1 {
    crate::execution::contract::DependencyCacheRefV1 {
        ecosystem: crate::execution::contract::DependencyCacheEcosystemV1::Cargo,
        task_id: "task-a".into(),
        project_id: "project-a".into(),
        resolved_integrity: format!("sha256:{}", "a".repeat(64)),
        target_arch: "x86_64".into(),
        target_id: "local".into(),
        manifest_sha256: "a".repeat(64),
        size_bytes: 1,
    }
}

#[test]
fn only_exact_existing_locked_offline_cargo_fetch_without_new_packages_is_supported() {
    let supported = need();
    assert!(is_supported_restore(&supported));
    for value in [
        "cargo fetch --locked",
        "cargo fetch --locked --offline --manifest-path x",
    ] {
        let mut candidate = need();
        candidate.command = value.into();
        assert!(!is_supported_restore(&candidate));
    }
    let mut introduced = need();
    introduced
        .introduced_packages
        .push(crate::harness::DependencyPackageIdentity {
            package: "sample".into(),
            version: "1.0.0".into(),
            source: "registry+https://index.crates.io".into(),
            integrity: format!("sha256:{}", "b".repeat(64)),
        });
    assert!(!is_supported_restore(&introduced));
}

#[test]
fn reused_receipt_preserves_cache_reference_and_acquisition_accounting() {
    let mut request = DependencyRequest {
        id: "dependency-prior".into(),
        task_id: "task-a".into(),
        need: need(),
        category: DependencyFailureCategory::DependencyRestoreRequired,
        decision: DependencyDecision::AutoAuthorize,
        rationale: "Prepared once".into(),
        risk: "Existing locked packages only".into(),
        status: RequestStatus::Prepared,
        preparation: Some(DependencyPreparationTelemetry {
            status: Some(PreparationStatus::Prepared),
            package_count: 645,
            cache_hits: 645,
            packages_downloaded: 0,
            bytes_downloaded: 0,
            authorization_source: Some(DependencyAuthorizationSource::User),
            cache_refs: vec![reference()],
            ..Default::default()
        }),
    };
    let expected_ref = request.preparation.as_ref().unwrap().cache_refs[0].clone();
    request = mark_reused(request);
    let preparation = request.preparation.unwrap();
    assert_eq!(
        preparation.status,
        Some(PreparationStatus::AlreadyAvailable)
    );
    assert_eq!(
        preparation.authorization_source,
        Some(DependencyAuthorizationSource::Automatic)
    );
    assert_eq!(preparation.cache_refs, vec![expected_ref]);
    assert_eq!(preparation.package_count, 645);
    assert_eq!(preparation.cache_hits, 645);
    assert_eq!(preparation.packages_downloaded, 0);
    assert_eq!(preparation.bytes_downloaded, 0);
}
