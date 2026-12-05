use super::super::*;
use crate::artifacts::planning_store::{PlanningStore, StoreError};

#[path = "store/completion.rs"]
mod completion;
#[path = "store/replay.rs"]
mod replay;
#[path = "store/task_batch.rs"]
mod task_batch;

struct Fixture(std::path::PathBuf, tempfile::TempDir);

impl Fixture {
    fn new() -> Self {
        let workspace = tempfile::tempdir().unwrap();
        let planning = workspace.path().join("planning");
        std::fs::create_dir(&planning).unwrap();
        Self(planning, workspace)
    }

    fn store(&self) -> PlanningStore {
        PlanningStore::new(
            uuid::Uuid::new_v4(),
            &self.0,
            crate::artifacts::planning_store::StoreMode::ManagedLocal,
        )
    }

    fn code_repo(&self) -> std::path::PathBuf {
        // Planning-store scans must never traverse a live Git object database.
        let root = self.1.path().join("code-repository");
        std::fs::create_dir_all(&root).unwrap();
        root
    }
}

#[test]
fn lifecycle_events_and_snapshots_commit_atomically_and_survive_reopen() {
    let fixture = Fixture::new();
    let feature_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    let create_event = uuid::Uuid::new_v4().hyphenated().to_string();
    let first_event = uuid::Uuid::new_v4().hyphenated().to_string();
    let store = fixture.store();
    let lifecycle = LifecycleStore::new(&store);
    let mut feature = FeatureGoal {
        schema_version: 1,
        feature_uid: feature_uid.clone(),
        original_intent: "persist an approved workflow".into(),
        draft: String::new(),
        scope: Vec::new(),
        non_goals: Vec::new(),
        revision: 0,
        phase: FeaturePhase::Exploring,
        approved_plan_sha256: None,
        plan_snapshot_uid: None,
        plan_snapshot_sha256: None,
        unresolved_questions: Vec::new(),
        decision_refs: Vec::new(),
        review_refs: Vec::new(),
        readiness_evidence_refs: Vec::new(),
        task_uids: Vec::new(),
    };
    lifecycle.create_feature(&feature, &create_event).unwrap();
    let packet = fixture.0.join("state");
    assert!(
        packet
            .join("lifecycle_features")
            .join(format!("{feature_uid}.json"))
            .is_file()
    );
    assert!(
        !packet
            .join("workflow")
            .join(format!("{feature_uid}.json"))
            .exists()
    );
    assert_eq!(lifecycle.load_feature(&feature_uid).unwrap().revision, 1);
    let changed = lifecycle
        .apply_feature_event(
            &feature_uid,
            1,
            &first_event,
            FeatureEvent::QuestionsRaised {
                questions: vec!["Confirm target repository".into()],
            },
        )
        .unwrap();
    assert_eq!(changed.revision, 2);
    assert_eq!(lifecycle.replay_feature(&feature_uid).unwrap(), changed);
    assert_eq!(
        lifecycle.load_feature(&feature_uid).unwrap().phase,
        FeaturePhase::AwaitingAnswers
    );

    let reopened_planning = fixture.store();
    let reopened = LifecycleStore::new(&reopened_planning);
    feature = reopened.load_feature(&feature_uid).unwrap();
    assert_eq!(feature.unresolved_questions, ["Confirm target repository"]);
    assert_eq!(reopened.replay_feature(&feature_uid).unwrap(), feature);
    assert_eq!(reopened.events_for_feature(&feature_uid).unwrap().len(), 2);
    assert!(matches!(
        reopened.apply_feature_event(
            &feature_uid,
            1,
            &uuid::Uuid::new_v4().to_string(),
            FeatureEvent::AnswersResolved,
        ),
        Err(StoreError::StaleRecordRevision { .. })
    ));
    assert!(
        packet
            .join("lifecycle_events")
            .join(format!("{first_event}.json"))
            .is_file()
    );
}

#[test]
fn event_identity_cannot_be_replayed_to_overwrite_a_feature() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let lifecycle = LifecycleStore::new(&store);
    let mut feature = FeatureGoal {
        schema_version: 1,
        feature_uid: uuid::Uuid::new_v4().hyphenated().to_string(),
        original_intent: "track decisions".into(),
        draft: String::new(),
        scope: Vec::new(),
        non_goals: Vec::new(),
        revision: 0,
        phase: FeaturePhase::Exploring,
        approved_plan_sha256: None,
        plan_snapshot_uid: None,
        plan_snapshot_sha256: None,
        unresolved_questions: Vec::new(),
        decision_refs: Vec::new(),
        review_refs: Vec::new(),
        readiness_evidence_refs: Vec::new(),
        task_uids: Vec::new(),
    };
    lifecycle
        .create_feature(&feature, &uuid::Uuid::new_v4().to_string())
        .unwrap();
    feature.revision = 1;
    let event_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    lifecycle
        .apply_feature_event(
            &feature.feature_uid,
            1,
            &event_uid,
            FeatureEvent::QuestionsRaised {
                questions: vec!["Need a decision".into()],
            },
        )
        .unwrap();
    assert!(matches!(
        lifecycle.apply_feature_event(
            &feature.feature_uid,
            2,
            &event_uid,
            FeatureEvent::AnswersResolved,
        ),
        Err(StoreError::StaleRecordRevision { .. })
    ));
}

#[test]
fn competing_user_and_manager_advances_have_one_durable_winner() {
    use std::sync::{Arc, Barrier};

    let fixture = Fixture::new();
    let store = fixture.store();
    let other_store = store.clone();
    let lifecycle = LifecycleStore::new(&store);
    let feature = FeatureGoal {
        schema_version: 1,
        feature_uid: uuid::Uuid::new_v4().hyphenated().to_string(),
        original_intent: "persist one winning transition".into(),
        draft: String::new(),
        scope: Vec::new(),
        non_goals: Vec::new(),
        revision: 0,
        phase: FeaturePhase::Exploring,
        approved_plan_sha256: None,
        plan_snapshot_uid: None,
        plan_snapshot_sha256: None,
        unresolved_questions: Vec::new(),
        decision_refs: Vec::new(),
        review_refs: Vec::new(),
        readiness_evidence_refs: Vec::new(),
        task_uids: Vec::new(),
    };
    let feature_uid = feature.feature_uid.clone();
    let create_event_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    lifecycle
        .create_feature(&feature, &create_event_uid)
        .unwrap();
    let revision = lifecycle.load_feature(&feature_uid).unwrap().revision;
    let barrier = Arc::new(Barrier::new(3));

    let manager_barrier = Arc::clone(&barrier);
    let manager_feature_uid = feature_uid.clone();
    let manager = std::thread::spawn(move || {
        let lifecycle = LifecycleStore::new(&store);
        manager_barrier.wait();
        lifecycle.apply_feature_event(
            &manager_feature_uid,
            revision,
            &uuid::Uuid::new_v4().hyphenated().to_string(),
            FeatureEvent::QuestionsRaised {
                questions: vec!["Choose a repository".into()],
            },
        )
    });

    let user_barrier = Arc::clone(&barrier);
    let user_feature_uid = feature_uid.clone();
    let user = std::thread::spawn(move || {
        let lifecycle = LifecycleStore::new(&other_store);
        user_barrier.wait();
        lifecycle.apply_feature_event(
            &user_feature_uid,
            revision,
            &uuid::Uuid::new_v4().hyphenated().to_string(),
            FeatureEvent::Cancel,
        )
    });

    barrier.wait();
    let outcomes = [manager.join().unwrap(), user.join().unwrap()];
    assert_eq!(outcomes.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        outcomes
            .iter()
            .filter(|result| matches!(result, Err(StoreError::StaleRecordRevision { .. })))
            .count(),
        1,
        "the losing coordinator must observe the persisted revision fence"
    );

    let final_store = fixture.store();
    let final_lifecycle = LifecycleStore::new(&final_store);
    let final_feature = final_lifecycle.load_feature(&feature_uid).unwrap();
    assert_eq!(final_feature.revision, revision + 1);
    assert!(matches!(
        final_feature.phase,
        FeaturePhase::AwaitingAnswers | FeaturePhase::Cancelled
    ));
    assert_eq!(
        final_lifecycle
            .events_for_feature(&feature_uid)
            .unwrap()
            .len(),
        2,
        "only creation and the winning transition may be durable"
    );
}
