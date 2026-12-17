use super::*;
use crate::execution::contract::{DependencyCacheEcosystemV1, DependencyCacheRefV1};
use crate::harness::resource_bridge::CacheSnapshot;
use crate::harness::{
    DependencyAuthorizationSource, DependencyDecision, DependencyKind, DependencyPreparationStatus,
    DependencyRequestStatus, PackageEcosystem,
};

fn request(id: &str, task_id: &str, lock_identity: &str) -> DependencyRequest {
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
            lockfile_identity: Some(lock_identity.into()),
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
fn recovery_uses_only_a_retained_matching_user_authorized_request() {
    const TASK_ID: &str = "00000000-0000-4000-8000-000000000001";
    const PROJECT_ID: &str = "00000000-0000-4000-8000-000000000002";
    const SELECTED_ID: &str = "00000000-0000-4000-8000-000000000003";
    const HISTORY_ONE_ID: &str = "00000000-0000-4000-8000-000000000004";
    const HISTORY_TWO_ID: &str = "00000000-0000-4000-8000-000000000005";
    const RETAINED_ID: &str = "00000000-0000-4000-8000-000000000006";
    const ANOTHER_ID: &str = "00000000-0000-4000-8000-000000000007";
    const DENIED_ID: &str = "00000000-0000-4000-8000-000000000008";
    const OTHER_TASK_ID: &str = "00000000-0000-4000-8000-000000000009";

    let lock_identity =
        crate::harness::resource_bridge::cargo_lockfile_identity_from_contents("version = 3\n")
            .unwrap();
    let root = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("registry-cache"), b"cached crate").unwrap();
    let snapshot = CacheSnapshot::capture(
        source.path(),
        TASK_ID,
        DependencyCacheEcosystemV1::Cargo,
        PROJECT_ID,
        &lock_identity,
        "x86_64",
        "local",
    )
    .unwrap();
    let reference: DependencyCacheRefV1 = snapshot.cache_ref.clone();
    reference.validate().unwrap();
    let mut other_manifest = reference.clone();
    other_manifest.manifest_sha256 = "f".repeat(64);
    let store = crate::execution::DependencyCacheSnapshotStore::new(root.path().join("store"));
    store.put(RETAINED_ID, &snapshot).unwrap();

    let authorized = |id: &str, task_id: &str| {
        let mut request = request(id, task_id, &lock_identity);
        request.preparation = Some(crate::harness::DependencyPreparationTelemetry {
            status: Some(DependencyPreparationStatus::Prepared),
            authorization_source: Some(DependencyAuthorizationSource::User),
            cache_refs: vec![reference.clone()],
            ..Default::default()
        });
        request
    };
    let selected = authorized(SELECTED_ID, TASK_ID);
    let missing_selected = selected.clone();
    let missing_error = store.get(&missing_selected.id, &reference).unwrap_err();
    assert!(
        missing_error
            .downcast_ref::<MissingDependencyCacheSnapshotDirectory>()
            .is_some()
    );
    assert_eq!(
        missing_error
            .downcast_ref::<std::io::Error>()
            .map(std::io::Error::kind),
        Some(std::io::ErrorKind::NotFound)
    );
    let mut missing_history = authorized(HISTORY_ONE_ID, TASK_ID);
    missing_history
        .preparation
        .as_mut()
        .unwrap()
        .cache_refs
        .push(reference.clone());
    let requests = [
        selected,
        missing_history,
        authorized(HISTORY_TWO_ID, TASK_ID),
        authorized(RETAINED_ID, TASK_ID),
    ];
    let selected_index = requests
        .iter()
        .position(|candidate| candidate.id == SELECTED_ID)
        .unwrap();
    let selected_request = super::super::selected_request(&requests, Some(SELECTED_ID))
        .unwrap()
        .unwrap();
    assert_eq!(selected_request.id, SELECTED_ID);
    super::super::validate_user_restore_authorization(selected_request).unwrap();
    assert!(
        super::super::selected_request(
            &[selected_request.clone(), selected_request.clone()],
            Some(SELECTED_ID)
        )
        .is_err()
    );
    let selected_scoped_refs = selected_request
        .preparation
        .as_ref()
        .unwrap()
        .cache_refs
        .iter()
        .filter(|candidate_ref| {
            super::super::cache_reference_matches(
                candidate_ref,
                TASK_ID,
                PROJECT_ID,
                "x86_64",
                &lock_identity,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(selected_scoped_refs, vec![&reference]);
    let mut selected_with_other_manifest = selected_request.clone();
    selected_with_other_manifest
        .preparation
        .as_mut()
        .unwrap()
        .cache_refs
        .push(other_manifest.clone());
    let selected_scoped_ref_count = selected_with_other_manifest
        .preparation
        .as_ref()
        .unwrap()
        .cache_refs
        .iter()
        .filter(|candidate_ref| {
            super::super::cache_reference_matches(
                candidate_ref,
                TASK_ID,
                PROJECT_ID,
                "x86_64",
                &lock_identity,
            )
        })
        .count();
    assert_eq!(selected_scoped_ref_count, 2);
    assert!(
        recover_retained_user_snapshot(
            &store,
            &requests,
            selected_index,
            TASK_ID,
            &lock_identity,
            &reference
        )
        .unwrap()
        .is_some()
    );

    assert!(
        recover_retained_user_snapshot(
            &store,
            &[authorized(RETAINED_ID, TASK_ID), missing_selected.clone()],
            1,
            TASK_ID,
            &lock_identity,
            &reference
        )
        .unwrap()
        .is_none()
    );

    let mut duplicate_refs = authorized(RETAINED_ID, TASK_ID);
    duplicate_refs
        .preparation
        .as_mut()
        .unwrap()
        .cache_refs
        .push(reference.clone());
    assert!(
        recover_retained_user_snapshot(
            &store,
            &[missing_selected.clone(), duplicate_refs],
            0,
            TASK_ID,
            &lock_identity,
            &reference
        )
        .is_err()
    );

    store.put(ANOTHER_ID, &snapshot).unwrap();
    let second_authorized = authorized(ANOTHER_ID, TASK_ID);
    assert!(
        recover_retained_user_snapshot(
            &store,
            &[
                missing_selected.clone(),
                authorized(RETAINED_ID, TASK_ID),
                second_authorized,
            ],
            0,
            TASK_ID,
            &lock_identity,
            &reference
        )
        .is_err()
    );

    let mut ambiguous_scope = authorized(ANOTHER_ID, TASK_ID);
    ambiguous_scope
        .preparation
        .as_mut()
        .unwrap()
        .cache_refs
        .push(other_manifest.clone());
    assert!(
        recover_retained_user_snapshot(
            &store,
            &[missing_selected.clone(), ambiguous_scope],
            0,
            TASK_ID,
            &lock_identity,
            &reference
        )
        .is_err()
    );

    let mut different_manifest_only = authorized(ANOTHER_ID, TASK_ID);
    different_manifest_only
        .preparation
        .as_mut()
        .unwrap()
        .cache_refs[0] = other_manifest;
    assert!(
        recover_retained_user_snapshot(
            &store,
            &[missing_selected.clone(), different_manifest_only],
            0,
            TASK_ID,
            &lock_identity,
            &reference
        )
        .unwrap()
        .is_none()
    );

    let duplicated_id = authorized(RETAINED_ID, TASK_ID);
    assert!(
        recover_retained_user_snapshot(
            &store,
            &[
                missing_selected.clone(),
                authorized(RETAINED_ID, TASK_ID),
                duplicated_id,
            ],
            0,
            TASK_ID,
            &lock_identity,
            &reference
        )
        .is_err()
    );

    let mut wrong_task = authorized(RETAINED_ID, TASK_ID);
    wrong_task.task_id = OTHER_TASK_ID.into();
    assert!(
        recover_retained_user_snapshot(
            &store,
            &[missing_selected.clone(), wrong_task],
            0,
            TASK_ID,
            &lock_identity,
            &reference
        )
        .unwrap()
        .is_none()
    );

    let mut later_denial = request(DENIED_ID, TASK_ID, &lock_identity);
    later_denial.status = DependencyRequestStatus::Denied;
    assert!(
        recover_retained_user_snapshot(
            &store,
            &[
                missing_selected.clone(),
                authorized(RETAINED_ID, TASK_ID),
                later_denial,
            ],
            0,
            TASK_ID,
            &lock_identity,
            &reference
        )
        .unwrap()
        .is_none()
    );

    let corrupt_store =
        crate::execution::DependencyCacheSnapshotStore::new(root.path().join("corrupt"));
    corrupt_store.put(RETAINED_ID, &snapshot).unwrap();
    let directory = std::fs::read_dir(root.path().join("corrupt"))
        .unwrap()
        .map(Result::unwrap)
        .find(|entry| entry.file_type().unwrap().is_dir())
        .unwrap()
        .path();
    std::fs::write(directory.join("snapshot.tar"), b"corrupt").unwrap();
    assert!(
        recover_retained_user_snapshot(
            &corrupt_store,
            &requests,
            0,
            TASK_ID,
            &lock_identity,
            &reference
        )
        .is_err()
    );
}
