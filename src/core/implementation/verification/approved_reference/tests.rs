use super::*;

#[test]
fn absent_feature_aggregate_preserves_standalone_task_behavior() {
    let missing = crate::artifacts::planning_store::StoreError::Io {
        path: std::path::PathBuf::from("state/lifecycle_features/feature.json"),
        source: std::io::Error::new(std::io::ErrorKind::NotFound, "missing"),
    };
    assert!(
        standalone_compatible_feature(Err(missing))
            .unwrap()
            .is_none()
    );

    let malformed = crate::artifacts::planning_store::StoreError::MalformedState(
        "invalid feature record".into(),
    );
    assert!(standalone_compatible_feature(Err(malformed)).is_err());
}

#[test]
fn reference_renders_distinct_requirement_ids_without_task_requirement_links() {
    let requirements = vec![
        ("REQ-1".into(), "Keep the approved product behavior.".into()),
        (
            "REQ-2".into(),
            "Preserve separate requirement identity.".into(),
        ),
    ];
    let context = render(&requirements, &[]);
    assert!(context.contains("REQ-1: Keep the approved product behavior."));
    assert!(context.contains("REQ-2: Preserve separate requirement identity."));
    assert!(context.contains("APPROVED ACCEPTANCE CRITERIA:\n(none recorded)"));
    assert!(context.len() <= MAX_REFERENCE_BYTES);
}

#[test]
fn reference_rejects_mismatched_bindings_and_oversized_rendering() {
    let task_uids = vec!["task-a".to_owned()];
    let binding = || {
        (
            TaskBinding {
                planning_item_uid: Some("planning-item-a"),
                requested_planning_item_uid: "planning-item-a",
                feature_uid: "feature-a",
                task_uid: "task-a",
                plan_hash: "hash-a",
            },
            FeatureBinding {
                feature_uid: "feature-a",
                task_uids: &task_uids,
                snapshot_uid: Some("snapshot-a"),
                snapshot_hash: Some("hash-a"),
                approved_hash: Some("hash-a"),
            },
            SnapshotBinding {
                uid: "snapshot-a",
                feature_uid: "feature-a",
                hash: "hash-a",
            },
        )
    };
    let (task, feature, snapshot) = binding();
    assert_ne!(task.planning_item_uid, Some(task.task_uid));
    assert!(bindings_match(task, feature, snapshot));

    let (task, mut feature, snapshot) = binding();
    feature.feature_uid = "feature-b";
    assert!(!bindings_match(task, feature, snapshot));

    let (task, feature, mut snapshot) = binding();
    snapshot.hash = "changed-hash";
    assert!(!bindings_match(task, feature, snapshot));

    let (mut task, feature, snapshot) = binding();
    task.requested_planning_item_uid = "task-a";
    assert!(!bindings_match(task, feature, snapshot));

    let oversized = render(&[("REQ-1".into(), "x".repeat(MAX_REFERENCE_BYTES))], &[]);
    assert!(oversized.len() > MAX_REFERENCE_BYTES);
}
