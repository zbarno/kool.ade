use super::*;

#[test]
fn capability_id_is_validated_and_bound_to_the_confirmed_snapshot_hash() {
    let markdown = format!(
        "{}\n## Capability ID\n\nself-improvement-lifecycle\n",
        spec()
    );
    let (identity, markdown) = identified(&markdown);
    let contract = crate::core::workflow::feature_contract(&markdown);
    let snapshot = PlanSnapshotV1::from_feature_with_original_goal(
        "CHG-021",
        &identity,
        &markdown,
        &contract,
        "planning_work:fixture:request_sha256:abc",
        "Add self-improvement lifecycle support",
    )
    .unwrap();
    assert_eq!(
        snapshot.capability_id.as_deref(),
        Some("self-improvement-lifecycle")
    );

    let mut tampered = snapshot.clone();
    tampered.capability_id = Some("other-capability".into());
    assert!(tampered.validate().is_err());

    let invalid = format!("{}\n## Capability ID\n\nSelf-Improvement\n", spec());
    let (identity, invalid) = identified(&invalid);
    let contract = crate::core::workflow::feature_contract(&invalid);
    assert!(
        PlanSnapshotV1::from_feature_with_original_goal(
            "CHG-021",
            &identity,
            &invalid,
            &contract,
            "planning_work:fixture:request_sha256:abc",
            "Add a capability",
        )
        .is_err()
    );
}

#[test]
fn capability_without_a_workflow_goal_uses_the_current_schema() {
    let markdown = format!(
        "{}\n## Capability ID\n\nself-improvement-lifecycle\n",
        spec()
    );
    let (identity, markdown) = identified(&markdown);
    let contract = crate::core::workflow::feature_contract(&markdown);
    let snapshot =
        PlanSnapshotV1::from_feature("CHG-021", &identity, &markdown, &contract).unwrap();

    assert_eq!(snapshot.schema_version, 3);
    assert!(snapshot.original_goal.is_empty());
    assert_eq!(
        snapshot.capability_id.as_deref(),
        Some("self-improvement-lifecycle")
    );
    snapshot.validate().unwrap();
}

#[test]
fn persisted_schema_one_and_two_snapshots_are_rejected() {
    use crate::artifacts::planning_store::{PlanningStore, StoreMode};
    let (identity, markdown) = identified(&spec());
    let contract = crate::core::workflow::feature_contract(&markdown);
    let snapshot =
        PlanSnapshotV1::from_feature("CHG-021", &identity, &markdown, &contract).unwrap();
    assert_eq!(snapshot.schema_version, 3);

    for old_schema_version in [1, 2] {
        let root = tempfile::tempdir().unwrap();
        let store = PlanningStore::new(uuid::Uuid::new_v4(), root.path(), StoreMode::ManagedLocal);
        let path = format!("state/lifecycle_plans/{}.json", snapshot.uid);
        let mut old_snapshot = serde_json::to_value(&snapshot).unwrap();
        old_snapshot["schemaVersion"] = serde_json::json!(old_schema_version);
        let record = serde_json::json!({
            "schemaVersion": 1,
            "uid": snapshot.uid,
            "createdAtMs": 1,
            "updatedAtMs": 1,
            "revision": 1,
            "data": old_snapshot,
        });
        store
            .transaction(&[(path, serde_json::to_vec(&record).unwrap())], None)
            .unwrap();

        assert!(
            crate::core::lifecycle::plan_snapshot::load_persisted(&store, &snapshot.uid).is_err(),
            "schema {old_schema_version} snapshots must not be imported into current state"
        );
    }
}
