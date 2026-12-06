use super::*;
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
    let mut app = crate::app::root::board_tests::fixture();
    let crate::app::root::Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    let store = &project.state.planning_store;
    let feature = Uuid::new_v4().to_string();
    assert!(
        AssignedSource::for_feature(project, &feature)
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
    assert!(AssignedSource::for_feature(project, &feature).is_err());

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
    project.planning_work.push(work);
    let source = AssignedSource::for_feature(project, &feature)
        .unwrap()
        .unwrap();
    assert_eq!(source.owner, owner);
    assert_eq!(source.intent, intent);
    let root = project.planning_work.last_mut().unwrap();
    root.planning_workflow.as_mut().unwrap().git_intent_revision = None;
    assert!(AssignedSource::for_feature(project, &feature).is_err());
}
