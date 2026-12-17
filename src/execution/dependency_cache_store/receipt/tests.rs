use super::*;
use crate::harness::{
    DependencyFailureCategory, DependencyPreparationStatus, DependencyPreparationTelemetry,
    DependencyRequest, DependencyRequestStatus, PackageEcosystem, resource_bridge::CacheSnapshot,
};

fn need() -> DependencyNeed {
    DependencyNeed {
        ecosystem: PackageEcosystem::Cargo,
        package: None,
        version: None,
        source: Some("https://index.crates.io".into()),
        command: "cargo fetch --locked --offline".into(),
        reason: "Initial restore reason".into(),
        kind: DependencyKind::ExistingRestore,
        lockfile_identity: Some(format!("sha256:{}", "a".repeat(64))),
        introduced_packages: Vec::new(),
    }
}

fn prepared(
    task_id: &str,
    cache_ref: crate::execution::contract::DependencyCacheRefV1,
) -> DependencyRequest {
    DependencyRequest {
        id: "dependency-33333333-3333-4333-8333-333333333333".into(),
        task_id: task_id.into(),
        need: need(),
        category: DependencyFailureCategory::DependencyRestoreRequired,
        decision: DependencyDecision::AutoAuthorize,
        rationale: "Policy-approved locked restore".into(),
        risk: "Existing locked packages only".into(),
        status: DependencyRequestStatus::Prepared,
        preparation: Some(DependencyPreparationTelemetry {
            status: Some(DependencyPreparationStatus::Prepared),
            package_count: 3,
            cache_hits: 3,
            cache_refs: vec![cache_ref],
            ..Default::default()
        }),
    }
}

#[test]
fn automatic_restore_receipt_survives_new_store_instance_and_latest_denial_replaces_it() {
    let root = tempfile::tempdir().unwrap();
    let task_id = "11111111-1111-4111-8111-111111111111";
    let project_id = "22222222-2222-4222-8222-222222222222";
    let source = tempfile::tempdir().unwrap();
    fs::write(source.path().join("crate.cache"), b"verified crate bytes").unwrap();
    let snapshot = CacheSnapshot::capture(
        source.path(),
        task_id,
        crate::execution::contract::DependencyCacheEcosystemV1::Cargo,
        project_id,
        need().lockfile_identity.as_deref().unwrap(),
        "amd64",
        "local",
    )
    .unwrap();
    let store = DependencyCacheSnapshotStore::new(root.path().join("snapshots"));
    let request = prepared(task_id, snapshot.cache_ref.clone());
    store.put(&request.id, &snapshot).unwrap();
    assert!(
        store
            .record_automatic_cargo_restore(&request, project_id, &snapshot.cache_ref, 0)
            .unwrap()
            .is_some()
    );

    let later_session_store = DependencyCacheSnapshotStore::new(root.path().join("snapshots"));
    let mut changed_reason = need();
    changed_reason.reason = "Correction attempt reason changed".into();
    let receipt = later_session_store
        .lookup_automatic_cargo_restore(task_id, project_id, &changed_reason)
        .unwrap();
    let RestoreReceiptLookup::Prepared(receipt) = receipt else {
        panic!("matching receipt should survive a broker/store restart");
    };
    assert_eq!(receipt.request_id, request.id);
    assert_eq!(receipt.revision, 1);
    assert_eq!(receipt.cache_ref, snapshot.cache_ref);
    assert_eq!(receipt.package_count, 3);
    assert_eq!(receipt.cache_hits, 3);
    assert_eq!(receipt.packages_downloaded, 0);

    later_session_store
        .invalidate_cargo_restore(task_id, project_id, &changed_reason, true)
        .unwrap();
    assert_eq!(
        later_session_store
            .receipt_revision(task_id, project_id, &changed_reason)
            .unwrap(),
        2
    );
    later_session_store
        .invalidate_cargo_restore(task_id, project_id, &changed_reason, false)
        .unwrap();
    assert!(
        later_session_store
            .record_automatic_cargo_restore(&request, project_id, &snapshot.cache_ref, 1)
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        later_session_store
            .lookup_automatic_cargo_restore(task_id, project_id, &need())
            .unwrap(),
        RestoreReceiptLookup::Denied
    ));
    let mut changed_lock = need();
    changed_lock.lockfile_identity = Some(format!("sha256:{}", "b".repeat(64)));
    assert!(matches!(
        later_session_store
            .lookup_automatic_cargo_restore(task_id, project_id, &changed_lock)
            .unwrap(),
        RestoreReceiptLookup::Missing
    ));
}

#[test]
fn receipt_limit_never_discards_denials_and_stale_scopes_keep_a_revision_guard() {
    let root = tempfile::tempdir().unwrap();
    let store = DependencyCacheSnapshotStore::new(root.path().join("snapshots"));
    let task_id = "11111111-1111-4111-8111-111111111111";
    let project_id = "22222222-2222-4222-8222-222222222222";
    let mut denied_scopes = Vec::new();
    for index in 0..512 {
        let mut scope = need();
        scope.lockfile_identity = Some(format!("sha256:{index}"));
        store
            .invalidate_cargo_restore(task_id, project_id, &scope, true)
            .unwrap();
        denied_scopes.push(scope);
    }
    let overflow = DependencyNeed {
        lockfile_identity: Some("sha256:overflow".into()),
        ..need()
    };
    assert!(
        store
            .invalidate_cargo_restore(task_id, project_id, &overflow, true)
            .is_err()
    );
    assert_eq!(
        fs::read_dir(root.path().join("snapshots/receipts"))
            .unwrap()
            .count(),
        512
    );
    assert!(matches!(
        store
            .lookup_automatic_cargo_restore(task_id, project_id, &denied_scopes[0])
            .unwrap(),
        RestoreReceiptLookup::Denied
    ));
}

#[test]
fn receipts_for_disjoint_keys_do_not_invalidate_each_others_revision() {
    let root = tempfile::tempdir().unwrap();
    let store = DependencyCacheSnapshotStore::new(root.path().join("snapshots"));
    let task_id = "11111111-1111-4111-8111-111111111111";
    let project_id = "22222222-2222-4222-8222-222222222222";
    let mut first = need();
    first.lockfile_identity = Some("sha256:first-key".into());
    let mut second = need();
    second.lockfile_identity = Some("sha256:second-key".into());
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let first_store = store.clone();
    let second_store = store.clone();
    let (first_revision, second_revision) = std::thread::scope(|scope| {
        let first_barrier = std::sync::Arc::clone(&barrier);
        let first_need = &first;
        let first_write = scope.spawn(move || {
            first_barrier.wait();
            first_store
                .write_receipt(
                    task_id,
                    project_id,
                    first_need,
                    ReceiptState::Invalidated { denied: false },
                    Some(0),
                )
                .unwrap()
        });
        let second_need = &second;
        let second_write = scope.spawn(move || {
            barrier.wait();
            second_store
                .write_receipt(
                    task_id,
                    project_id,
                    second_need,
                    ReceiptState::Invalidated { denied: false },
                    Some(0),
                )
                .unwrap()
        });
        (first_write.join().unwrap(), second_write.join().unwrap())
    });
    let first_revision = first_revision.expect("first scoped write should succeed");
    let second_revision = second_revision.expect("disjoint scoped write should succeed");
    assert_ne!(first_revision, second_revision);
    store
        .validate_receipt_revision(task_id, project_id, &first, first_revision)
        .unwrap();
    store
        .validate_receipt_revision(task_id, project_id, &second, second_revision)
        .unwrap();
}
