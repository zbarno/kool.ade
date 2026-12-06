use super::*;
use crate::artifacts::planning_store::StoreMode;
use crate::core::{
    executable_workflow::{PlanningBinding, PlanningStage, PlanningTemplate},
    git_intent::PublicationModeV1,
    planning_work::Work,
};

/// Exercises the stored feature-to-task binding together with the board's approved
/// Git intent. An intent validator alone cannot detect selection of another task.
/// Local synthetic project only, with one small task-goal record and no provider.
#[test]
fn readiness_requires_the_owning_tasks_current_git_intent() {
    let root = tempfile::tempdir().unwrap();
    let store = &PlanningStore::new(Uuid::new_v4(), root.path(), StoreMode::ManagedLocal);
    let mut work_items = Vec::new();
    let feature = Uuid::new_v4().to_string();
    assert!(
        AssignedSource::for_feature(store, &work_items, &feature)
            .unwrap()
            .is_none()
    );
    let mut work = Work::new(
        "feature".into(),
        "Feature".into(),
        "Inspect".into(),
        String::new(),
    );
    let owner = Uuid::parse_str(&work.uid).unwrap();
    let (path, bytes) =
        plan_snapshot::prepare_task_goal(store, owner, &feature, "Inspect the assigned source")
            .unwrap();
    store.atomic_create(path, &bytes).unwrap();
    assert!(AssignedSource::for_feature(store, &work_items, &feature).is_err());

    let intent = GitIntentV1::approve(
        "root".into(),
        "topic".into(),
        "a".repeat(40),
        "main".into(),
        PublicationModeV1::HoldForReview,
        None,
    )
    .unwrap();
    work.git_intents.insert("root".into(), intent.clone());
    work.planning_workflow = Some(PlanningBinding {
        approved_planning_run: None,
        pending_planning_run: None,
        prior_feature_uids: Default::default(),
        implementation_migration: None,
        pending_implementation_migration: None,
        execution: Uuid::new_v4(),
        template: PlanningTemplate::Feature,
        stage: PlanningStage::Running,
        git_intent_revision: Some(intent.approval_revision.clone()),
    });
    work_items.push(work);
    let source = AssignedSource::for_feature(store, &work_items, &feature)
        .unwrap()
        .unwrap();
    assert_eq!(source.owner, owner);
    assert_eq!(source.intent, intent);
    let root = work_items.last_mut().unwrap();
    root.planning_workflow.as_mut().unwrap().git_intent_revision = None;
    assert!(AssignedSource::for_feature(store, &work_items, &feature).is_err());
}

/// The legacy plan's immutable feature link scopes source to its owning task.
/// A Git intent validator alone cannot detect an unrelated or ambiguous root.
/// Uses a private local store and synthetic Git metadata, with no provider.
#[test]
fn legacy_plan_uses_only_its_unambiguous_approved_root_intent() {
    let root = tempfile::tempdir().unwrap();
    let store = PlanningStore::new(Uuid::new_v4(), root.path(), StoreMode::ManagedLocal);
    let feature = Uuid::new_v4().to_string();
    let mut task = Work::new(
        "intent".into(),
        "Feature".into(),
        "Inspect assigned source".into(),
        String::new(),
    );
    task.feature_uid = Some(feature.clone());
    let expected = GitIntentV1::approve(
        "root".into(),
        "assigned-branch".into(),
        "b".repeat(40),
        "main".into(),
        PublicationModeV1::HoldForReview,
        None,
    )
    .unwrap();
    task.git_intents.insert("root".into(), expected.clone());

    let assigned = AssignedSource::for_feature(&store, std::slice::from_ref(&task), &feature)
        .unwrap()
        .unwrap();
    assert_eq!(assigned.intent, expected);
    assert_eq!(assigned.owner.to_string(), task.uid);

    let wrong_feature = Uuid::new_v4().to_string();
    assert!(
        AssignedSource::for_feature(&store, std::slice::from_ref(&task), &wrong_feature)
            .unwrap()
            .is_none()
    );
    let mut other = task.clone();
    other.uid = Uuid::new_v4().to_string();
    assert!(
        AssignedSource::for_feature(&store, &[task.clone(), other], &feature)
            .unwrap()
            .is_none()
    );

    task.git_intents.get_mut("root").unwrap().source_ref = "different-branch".into();
    assert!(AssignedSource::for_feature(&store, &[task], &feature).is_err());
}
