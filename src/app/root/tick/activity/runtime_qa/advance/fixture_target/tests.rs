use super::*;
use crate::{
    app::root::tick::activity::runtime_qa::test_support::dispatch_fixture,
    artifacts::planning_store::{PlanningStore, StoreMode},
    runtime_qa::{QaPlatform, desktop_git_fixture},
};

#[test]
fn fixture_target_can_change_build_inputs_but_must_keep_the_reviewed_scope() {
    let dir = tempfile::tempdir().unwrap();
    let planning = PlanningStore::new(uuid::Uuid::new_v4(), dir.path(), StoreMode::ManagedLocal);
    let (_, previous, _) = dispatch_fixture::queued_task(&LifecycleStore::new(&planning));
    let mut replacement = QaRunRequestV1 {
        target_id: Some("user-fixture-target".into()),
        qa_run_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        execution_session_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        test_data_fixture_ref: Some("git-bundle-v1:dist/example.bundle".into()),
        build_artifact_sha256: "9".repeat(64),
        relevant_platforms: vec![QaPlatform::LinuxDesktop],
        ..previous.clone()
    };
    assert!(preserves_review(&previous, &replacement));
    replacement.acceptance_criteria[0].push_str(" with changed scope");
    assert!(!preserves_review(&previous, &replacement));
}

#[test]
fn selected_empty_desktop_target_replacement_requires_the_exact_pending_synthetic_request() {
    let dir = tempfile::tempdir().unwrap();
    let planning = PlanningStore::new(uuid::Uuid::new_v4(), dir.path(), StoreMode::ManagedLocal);
    let lifecycle = LifecycleStore::new(&planning);
    let (task_uid, mut previous, _) = dispatch_fixture::queued_task(&lifecycle);
    let mut task = lifecycle
        .runtime_qa_candidates()
        .unwrap()
        .into_iter()
        .find(|task| task.task_uid == task_uid)
        .unwrap();
    previous.target_id = Some("old-target".into());
    previous.relevant_platforms = vec![QaPlatform::LinuxDesktop];
    previous.test_data_fixture_ref = Some(desktop_git_fixture::EMPTY_OFFLINE_REFERENCE.into());
    task.qa_execution.as_mut().unwrap().request = Some(previous.clone());

    let mut replacement = previous.clone();
    replacement.target_id = Some("user-target-new".into());
    replacement.qa_run_id = uuid::Uuid::new_v4().hyphenated().to_string();
    replacement.execution_session_id = uuid::Uuid::new_v4().hyphenated().to_string();
    replacement.test_data_fixture_ref = None;
    let target = crate::project_runtime::AppTargetV1 {
        target_id: "user-target-new".into(),
        owning_task_id: task_uid.clone(),
        repository_id: "synthetic-repository".into(),
        app_surface: crate::project_runtime::AppSurface::LinuxDesktop,
        project_relative_root: ".".into(),
        build_recipe_ref: None,
        test_recipe_refs: vec![],
        start_recipe_ref: None,
        readiness_probe_ref: None,
        artifact_spec_ref: None,
        fixture_ref: None,
        required_dependencies: vec![],
        supported_driver_ids: vec![],
        port_needs: vec![],
        environment_policy_ref: "synthetic-policy".into(),
        capability_state: crate::project_runtime::TargetCapabilityState::ReadyButUntested,
    };

    assert!(pending_undispatched_request(&task, &previous));
    assert!(is_empty_fixture_replacement(&previous, &target));
    assert!(preserves_review(&previous, &replacement));

    replacement.author_run_id = uuid::Uuid::new_v4().hyphenated().to_string();
    assert!(!preserves_review(&previous, &replacement));
    replacement
        .author_run_id
        .clone_from(&previous.author_run_id);
    replacement.complete_diff_hash = "0".repeat(64);
    assert!(!preserves_review(&previous, &replacement));
    replacement
        .complete_diff_hash
        .clone_from(&previous.complete_diff_hash);
    replacement.approved_spec_hash = "1".repeat(64);
    assert!(!preserves_review(&previous, &replacement));

    let mut unsupported = target.clone();
    unsupported.app_surface = crate::project_runtime::AppSurface::Web;
    assert!(!is_empty_fixture_replacement(&previous, &unsupported));
    let mut same_target = target.clone();
    same_target.target_id = "old-target".into();
    assert!(!is_empty_fixture_replacement(&previous, &same_target));
    let mut fixture_target = target;
    fixture_target.fixture_ref = Some("other-fixture".into());
    assert!(!is_empty_fixture_replacement(&previous, &fixture_target));

    task.qa_execution.as_mut().unwrap().request = None;
    assert!(!pending_undispatched_request(&task, &previous));
    task.qa_execution.as_mut().unwrap().request = Some(previous.clone());
    task.qa_execution.as_mut().unwrap().status =
        crate::core::lifecycle::QaExecutionStatusV1::Running;
    assert!(!pending_undispatched_request(&task, &previous));
}
