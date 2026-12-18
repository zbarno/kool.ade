use super::super::{EventProjection, event_path, event_record};
use super::*;
use crate::{
    artifacts::planning_store::{PlanningStore, RecordRevisionCheck, StoreMode, paths},
    core::lifecycle::{LifecycleActor, LifecycleEventKind, TaskEvent},
};

struct Fixture(std::path::PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "koolade-atomic-lifecycle-transition-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn store(&self) -> PlanningStore {
        PlanningStore::new(uuid::Uuid::new_v4(), &self.0, StoreMode::ManagedLocal)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn id() -> String {
    uuid::Uuid::new_v4().hyphenated().to_string()
}

fn records(store: &PlanningStore) -> (String, String, Snapshot<String>, LifecycleEventRecord) {
    let lifecycle_uid = id();
    let ticket_uid = id();
    let intent_uid = id();
    let feature_uid = id();
    let identities = [&ticket_uid, &intent_uid, &feature_uid, &lifecycle_uid];
    for (index, identity) in identities.iter().enumerate() {
        assert!(identities[..index].iter().all(|prior| prior != identity));
    }
    let snapshot_path = format!("state/lifecycle_tasks/{lifecycle_uid}.json");
    let work_path = format!("{}/{intent_uid}.json", paths::WORK_RECORDS);
    let snapshot = Snapshot {
        uid: lifecycle_uid.clone(),
        schema_version: 1,
        created_at_ms: 1,
        updated_at_ms: 1,
        revision: 1,
        record: "before".to_owned(),
    };
    store
        .atomic_write(&snapshot_path, &serde_json::to_vec(&snapshot).unwrap())
        .unwrap();
    store
        .atomic_write(
            &work_path,
            &serde_json::to_vec(&serde_json::json!({
                "uid": intent_uid,
                "schemaVersion": 1,
                "createdAtMs": 1,
                "updatedAtMs": 1,
                "revision": 1,
                "value": "before"
            }))
            .unwrap(),
        )
        .unwrap();
    let event = event_record(
        &id(),
        &feature_uid,
        Some(&lifecycle_uid),
        1,
        LifecycleActor::User,
        LifecycleEventKind::Task(TaskEvent::Cancel),
        EventProjection::default(),
    )
    .unwrap();
    (snapshot_path, work_path, snapshot, event)
}

fn proposed(snapshot: &Snapshot<String>) -> Snapshot<String> {
    Snapshot {
        revision: 2,
        updated_at_ms: 2,
        record: "after".to_owned(),
        ..snapshot.clone()
    }
}

fn transition(
    store: &PlanningStore,
    snapshot_path: String,
    work_path: String,
    snapshot: Snapshot<String>,
    event: LifecycleEventRecord,
    work_expected_revision: u64,
) -> Result<(), StoreError> {
    append_transition_with_record_changes(
        store,
        &snapshot_path,
        &proposed(&snapshot),
        1,
        event_path(&event.uid).unwrap(),
        event,
        AdditionalTransition {
            changes: vec![(
                work_path.clone(),
                serde_json::to_vec(&serde_json::json!({
                    "uid": work_path.rsplit('/').next().unwrap().trim_end_matches(".json"),
                    "schemaVersion": 1,
                    "createdAtMs": 1,
                    "updatedAtMs": 2,
                    "revision": 2,
                    "value": "after"
                }))
                .unwrap(),
            )],
            checks: vec![RecordRevisionCheck {
                path: work_path,
                expected_revision: work_expected_revision,
            }],
        },
    )
}

#[test]
fn lifecycle_snapshot_event_queue_and_work_record_commit_together() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let (snapshot_path, work_path, snapshot, event) = records(&store);
    transition(
        &store,
        snapshot_path.clone(),
        work_path.clone(),
        snapshot,
        event.clone(),
        1,
    )
    .unwrap();

    let (saved_snapshot, _) = store
        .read_record::<Snapshot<String>>(&snapshot_path)
        .unwrap();
    let saved_work: serde_json::Value =
        serde_json::from_slice(&store.read(&work_path).unwrap()).unwrap();
    assert_eq!(saved_snapshot.record, "after");
    assert_eq!(saved_work["revision"], 2);
    assert_eq!(saved_work["value"], "after");
    assert!(store.read(event_path(&event.uid).unwrap()).is_ok());
}

#[test]
fn stale_work_record_refuses_the_whole_lifecycle_transition() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let (snapshot_path, work_path, snapshot, event) = records(&store);
    assert!(
        transition(
            &store,
            snapshot_path.clone(),
            work_path.clone(),
            snapshot,
            event.clone(),
            0,
        )
        .is_err()
    );

    let (saved_snapshot, _) = store
        .read_record::<Snapshot<String>>(&snapshot_path)
        .unwrap();
    let saved_work: serde_json::Value =
        serde_json::from_slice(&store.read(&work_path).unwrap()).unwrap();
    assert_eq!(saved_snapshot.record, "before");
    assert_eq!(saved_work["revision"], 1);
    assert_eq!(saved_work["value"], "before");
    assert!(store.read(event_path(&event.uid).unwrap()).is_err());
}

#[test]
fn newer_corrective_owner_revision_refuses_begin_without_partial_transition() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let (snapshot_path, owner_path, snapshot, _) = records(&store);
    let newer_owner = serde_json::json!({
        "uid": owner_path.rsplit('/').next().unwrap().trim_end_matches(".json"),
        "schemaVersion": 1,
        "createdAtMs": 1,
        "updatedAtMs": 2,
        "revision": 2,
        "value": "newer task decision"
    });
    store
        .atomic_write(&owner_path, &serde_json::to_vec(&newer_owner).unwrap())
        .unwrap();
    let event = event_record(
        &id(),
        &id(),
        Some(&snapshot.uid),
        snapshot.revision,
        LifecycleActor::Worker,
        LifecycleEventKind::Task(TaskEvent::BeginConsolidatedRepair),
        EventProjection::default(),
    )
    .unwrap();

    let result = append_transition_with_additional_checks(
        &store,
        &snapshot_path,
        &proposed(&snapshot),
        snapshot.revision,
        event_path(&event.uid).unwrap(),
        event.clone(),
        AdditionalTransition {
            changes: Vec::new(),
            checks: vec![RecordRevisionCheck {
                path: owner_path.clone(),
                expected_revision: 1,
            }],
        },
    );
    assert!(result.is_err());

    let (saved_snapshot, _) = store
        .read_record::<Snapshot<String>>(&snapshot_path)
        .unwrap();
    let saved_owner: serde_json::Value =
        serde_json::from_slice(&store.read(&owner_path).unwrap()).unwrap();
    assert_eq!(saved_snapshot.record, "before");
    assert_eq!(saved_owner["revision"], 2);
    assert!(store.read(event_path(&event.uid).unwrap()).is_err());
}

#[test]
fn newer_corrective_owner_revision_refuses_dispatch_claim_without_partial_transition() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let (snapshot_path, owner_path, snapshot, _) = records(&store);
    let newer_owner = serde_json::json!({
        "uid": owner_path.rsplit('/').next().unwrap().trim_end_matches(".json"),
        "schemaVersion": 1,
        "createdAtMs": 1,
        "updatedAtMs": 2,
        "revision": 2,
        "value": "newer task decision"
    });
    store
        .atomic_write(&owner_path, &serde_json::to_vec(&newer_owner).unwrap())
        .unwrap();
    let event = event_record(
        &id(),
        &id(),
        Some(&snapshot.uid),
        snapshot.revision,
        LifecycleActor::Worker,
        LifecycleEventKind::Task(TaskEvent::ConsolidatedRepairDispatchClaimed {
            review_subject_sha256: "a".repeat(64),
            reviewed_head_sha: "b".repeat(40),
            blocking_finding_ids: vec!["synthetic-finding".into()],
        }),
        EventProjection::default(),
    )
    .unwrap();

    let result = append_transition_with_additional_checks(
        &store,
        &snapshot_path,
        &proposed(&snapshot),
        snapshot.revision,
        event_path(&event.uid).unwrap(),
        event.clone(),
        AdditionalTransition {
            changes: Vec::new(),
            checks: vec![RecordRevisionCheck {
                path: owner_path.clone(),
                expected_revision: 1,
            }],
        },
    );
    assert!(result.is_err());

    let (saved_snapshot, _) = store
        .read_record::<Snapshot<String>>(&snapshot_path)
        .unwrap();
    let saved_owner: serde_json::Value =
        serde_json::from_slice(&store.read(&owner_path).unwrap()).unwrap();
    assert_eq!(saved_snapshot.record, "before");
    assert_eq!(saved_owner["revision"], 2);
    assert!(store.read(event_path(&event.uid).unwrap()).is_err());
}
