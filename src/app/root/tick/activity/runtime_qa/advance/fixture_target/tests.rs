use super::*;
use crate::{
    app::root::tick::activity::runtime_qa::test_support::dispatch_fixture,
    artifacts::planning_store::{PlanningStore, StoreMode},
    runtime_qa::QaPlatform,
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
