use super::*;
use crate::{
    artifacts::planning_store::{PlanningStore, StoreMode},
    core::lifecycle::LifecycleStore,
    runtime_qa::QaPlatform,
};

fn saved_task() -> (tempfile::TempDir, TaskRecord, QaRunRequestV1) {
    let root = tempfile::tempdir().unwrap();
    let planning = PlanningStore::new(uuid::Uuid::new_v4(), root.path(), StoreMode::ManagedLocal);
    let lifecycle = LifecycleStore::new(&planning);
    let (task_uid, mut request, revision) =
        crate::app::root::tick::activity::runtime_qa::test_support::dispatch_fixture::queued_task(
            &lifecycle,
        );
    request.relevant_platforms = vec![QaPlatform::LinuxDesktop];
    request.test_data_fixture_ref =
        Some(crate::runtime_qa::desktop_git_fixture::EMPTY_OFFLINE_REFERENCE.into());
    let task = lifecycle
        .queue_runtime_qa(
            &task_uid,
            revision,
            &uuid::Uuid::new_v4().hyphenated().to_string(),
            request.clone(),
        )
        .unwrap();
    (root, task, request)
}

fn generated_target(saved: &QaRunRequestV1) -> QaRunRequestV1 {
    let mut target = saved.clone();
    target.qa_run_id = uuid::Uuid::new_v4().hyphenated().to_string();
    target.execution_session_id = uuid::Uuid::new_v4().hyphenated().to_string();
    target.test_data_fixture_ref = None;
    target
}

#[test]
fn replay_rehydrates_exact_saved_synthetic_identity_after_field_comparison() {
    let (_root, task, saved) = saved_task();
    let mut target = generated_target(&saved);
    preserve_empty_fixture_request(&task, &mut target, SavedRequestIntent::Replay).unwrap();
    assert_eq!(target.qa_run_id, saved.qa_run_id);
    assert_eq!(target.execution_session_id, saved.execution_session_id);
    assert_eq!(target.test_data_fixture_ref, saved.test_data_fixture_ref);
}

#[test]
fn replay_accepts_only_the_exact_approved_empty_fixture_on_generated_target() {
    let (_root, task, saved) = saved_task();
    let mut target = generated_target(&saved);
    target.test_data_fixture_ref = saved.test_data_fixture_ref.clone();
    preserve_empty_fixture_request(&task, &mut target, SavedRequestIntent::Replay).unwrap();
    assert_eq!(target.qa_run_id, saved.qa_run_id);
    assert_eq!(target.execution_session_id, saved.execution_session_id);
    assert_eq!(target.test_data_fixture_ref, saved.test_data_fixture_ref);

    let mut different_fixture = generated_target(&saved);
    different_fixture.test_data_fixture_ref = Some("git-bundle-v1:other.bundle".into());
    assert!(
        preserve_empty_fixture_request(&task, &mut different_fixture, SavedRequestIntent::Replay)
            .is_err()
    );
}

#[test]
fn new_request_keeps_fixture_with_fresh_ids_and_rejects_mutated_target() {
    let (_root, task, saved) = saved_task();
    let mut target = generated_target(&saved);
    preserve_empty_fixture_request(&task, &mut target, SavedRequestIntent::New).unwrap();
    assert_ne!(target.qa_run_id, saved.qa_run_id);
    assert_ne!(target.qa_run_id, saved.execution_session_id);
    assert_ne!(target.execution_session_id, saved.qa_run_id);
    assert_ne!(target.execution_session_id, saved.execution_session_id);
    assert_eq!(target.test_data_fixture_ref, saved.test_data_fixture_ref);

    let mut mutated = generated_target(&saved);
    mutated.acceptance_criteria.push("stale change".into());
    assert!(preserve_empty_fixture_request(&task, &mut mutated, SavedRequestIntent::New).is_err());
}

#[test]
fn selected_target_replacement_is_explicit_and_requires_a_new_target_and_identities() {
    let (_root, task, saved) = saved_task();
    let mut replacement = generated_target(&saved);
    replacement.target_id = Some("user-target-replacement".into());
    preserve_empty_fixture_request(
        &task,
        &mut replacement,
        SavedRequestIntent::SelectedTargetReplacement,
    )
    .unwrap();
    assert!(replacement.test_data_fixture_ref.is_none());
    assert_ne!(replacement.qa_run_id, saved.qa_run_id);
    assert_ne!(replacement.execution_session_id, saved.execution_session_id);

    let mut same_target = generated_target(&saved);
    preserve_empty_fixture_request(
        &task,
        &mut same_target,
        SavedRequestIntent::SelectedTargetReplacement,
    )
    .unwrap_err();
    let mut reused_identity = generated_target(&saved);
    reused_identity.target_id = Some("user-target-replacement".into());
    reused_identity.qa_run_id.clone_from(&saved.qa_run_id);
    preserve_empty_fixture_request(
        &task,
        &mut reused_identity,
        SavedRequestIntent::SelectedTargetReplacement,
    )
    .unwrap_err();
}
