use sha2::{Digest as _, Sha256};

use super::*;
use crate::{
    app::root::tick::activity::runtime_qa::test_support::dispatch_fixture,
    artifacts::planning_store::{PlanningStore, StoreMode},
    core::lifecycle::{GateActor, GateDecision, GateReceipt, TaskEvent},
    execution::docker::images::RuntimeProfile,
    runtime_qa::{
        QaDriverActionV1, QaScenarioProposalV1, QaScenarioStepV1, QaScenarioV1, RuntimeQaStore,
    },
};

fn id() -> String {
    uuid::Uuid::new_v4().hyphenated().to_string()
}

fn pending_legacy_request(lifecycle: &LifecycleStore<'_>) -> (TaskRecord, QaRunRequestV1) {
    let (task_uid, mut previous, revision) = dispatch_fixture::queued_task(lifecycle);
    previous.mode = QaRunMode::LegacyNonGating;
    previous.schema_version = 2;
    previous.runtime_image_profile = Some(RuntimeProfile::BrowserQa);
    let task = lifecycle
        .queue_runtime_qa(&task_uid, revision, &id(), previous.clone())
        .unwrap();
    (task, previous)
}

fn production_request(previous: &QaRunRequestV1) -> QaRunRequestV1 {
    QaRunRequestV1 {
        mode: QaRunMode::Production,
        qa_run_id: id(),
        execution_session_id: id(),
        ..previous.clone()
    }
}

#[test]
fn only_the_exact_pinned_production_image_can_refresh_the_request() {
    let mut lock = ImageLock::bundled().unwrap();
    let variant = &mut lock.profiles.get_mut("browser_qa").unwrap()[0];
    variant.runtime_enabled = false;
    let digest = variant.digest.clone();
    let root = tempfile::tempdir().unwrap();
    let planning = PlanningStore::new(uuid::Uuid::new_v4(), root.path(), StoreMode::ManagedLocal);
    let (_, mut previous) = pending_legacy_request(&LifecycleStore::new(&planning));
    previous.runtime_image_digest = Some(digest);

    assert!(!production_image_matches(&lock, &previous));
    lock.profiles.get_mut("browser_qa").unwrap()[0].runtime_enabled = true;
    assert!(production_image_matches(&lock, &previous));
    previous.runtime_image_digest = Some(format!("sha256:{}", "f".repeat(64)));
    assert!(!production_image_matches(&lock, &previous));
}

#[test]
// The release transition crosses the file-backed lifecycle and scenario
// stores. Only the fresh request can be claimed, and its approval cannot
// come from the old run. File-backed fixtures only, with no Docker or network.
fn pending_legacy_request_gets_a_new_request_and_keeps_its_approval_history() {
    let root = tempfile::tempdir().unwrap();
    let planning = PlanningStore::new(uuid::Uuid::new_v4(), root.path(), StoreMode::ManagedLocal);
    let lifecycle = LifecycleStore::new(&planning);
    let (task, previous) = pending_legacy_request(&lifecycle);
    let qa_root = root.path().join("qa");
    let runtime = RuntimeQaStore::new(&qa_root);
    seed_legacy_approval(&qa_root, &previous, task.revision);
    let replacement = production_request(&previous);

    let mut changed = replacement.clone();
    changed.test_data_fixture_ref = Some("a-different-fixture".into());
    assert!(!queue_replacement(&lifecycle, &task, &previous, changed).unwrap());
    assert!(queue_replacement(&lifecycle, &task, &previous, replacement.clone()).unwrap());
    let refreshed = lifecycle.load_task(&task.task_uid).unwrap();
    let execution = refreshed.qa_execution.unwrap();
    assert_eq!(execution.status, QaExecutionStatusV1::Pending);
    assert_eq!(execution.request, Some(replacement.clone()));
    assert_eq!(execution.request_task_revision, Some(task.revision));
    assert_eq!(execution.dispatch_task_revision, None);
    assert!(
        runtime
            .load_approved_scenario_proposal(&previous, task.revision)
            .is_ok()
    );
    assert!(
        runtime
            .load_approved_scenario_proposal(&replacement, refreshed.revision)
            .is_err()
    );
    assert!(
        lifecycle
            .claim_runtime_qa_worker(&task.task_uid, task.revision, &id(), &previous)
            .is_err()
    );
}

#[test]
// A second application handle can win the durable claim before replacement.
// The stale snapshot must lose, and the Running snapshot must remain intact.
// Uses the local file-backed lifecycle store without external dependencies.
fn a_claimed_legacy_run_cannot_be_replaced() {
    let root = tempfile::tempdir().unwrap();
    let project_id = uuid::Uuid::new_v4();
    let planning = PlanningStore::new(project_id, root.path(), StoreMode::ManagedLocal);
    let lifecycle = LifecycleStore::new(&planning);
    let (pending, previous) = pending_legacy_request(&lifecycle);
    let other_planning = PlanningStore::new(project_id, root.path(), StoreMode::ManagedLocal);
    let old_lifecycle = LifecycleStore::new(&other_planning);
    assert!(
        old_lifecycle
            .claim_runtime_qa_worker(&pending.task_uid, pending.revision, &id(), &previous)
            .is_err()
    );
    // Reproduce the durable event an earlier version would already have written.
    let claimed = old_lifecycle
        .apply_task_event(
            &pending.task_uid,
            pending.revision,
            &id(),
            TaskEvent::RuntimeQaWorkerStarted {
                request_id: previous.qa_run_id.clone(),
            },
        )
        .unwrap();
    let replacement = production_request(&previous);

    assert!(queue_replacement(&lifecycle, &pending, &previous, replacement.clone()).is_err());
    assert!(!queue_replacement(&lifecycle, &claimed, &previous, replacement).unwrap());
    assert_eq!(lifecycle.load_task(&pending.task_uid).unwrap(), claimed);
}

fn seed_legacy_approval(qa_root: &std::path::Path, request: &QaRunRequestV1, task_revision: u64) {
    let scenario = QaScenarioV1 {
        schema_version: 1,
        id: id(),
        requirement_ids: request.requirement_ids.clone(),
        preconditions: vec![],
        steps: vec![QaScenarioStepV1 {
            driver_action: QaDriverActionV1::NavigateAllowedUrl {
                url: "http://qa-service/".into(),
            },
            expected_state: Some("Task preview is visible".into()),
            screenshot_checkpoint: true,
        }],
        expected_results: vec!["Task preview is visible".into()],
        negative_paths: vec![],
        visual_expectations: vec![],
        redaction_regions: vec![],
        priority: 1,
    };
    let proposal = QaScenarioProposalV1::new(request, task_revision, vec![scenario]).unwrap();
    let approval = GateReceipt {
        receipt_uid: id(),
        subject_uid: request.parent_task_uid.clone(),
        subject_sha256: proposal.scenario_sha256.clone(),
        actor: GateActor::User,
        decision: GateDecision::Approved,
        recorded_at_unix_ms: 1,
        evidence_refs: vec![
            format!("runtime-qa:{}/approved-scenarios", request.qa_run_id),
            format!(
                "runtime-qa:{}/proposal:{}:task-revision:{task_revision}",
                request.qa_run_id,
                proposal.proposal_sha256().unwrap()
            ),
        ],
        prompt_sha256: None,
        prompt_manifest: None,
        reviewer_run_id: None,
        author_run_id: None,
        reviewer_session_id: None,
        author_session_id: None,
    };
    let run = qa_root.join(&request.qa_run_id);
    std::fs::create_dir_all(&run).unwrap();
    std::fs::write(
        run.join("scenario-proposal-v2.json"),
        serde_json::to_vec(&proposal).unwrap(),
    )
    .unwrap();
    let record = serde_json::json!({
        "schema_version": 1,
        "qa_run_id": request.qa_run_id,
        "request_sha256": format!("{:x}", Sha256::digest(serde_json::to_vec(request).unwrap())),
        "scenario_sha256": proposal.scenario_sha256,
        "scenarios": proposal.scenarios,
        "execution_target": crate::runtime_qa::QaExecutionTargetV1::IsolatedContainer,
        "proposal_sha256": proposal.proposal_sha256().unwrap(),
        "task_revision": task_revision,
        "approval": approval,
    });
    std::fs::write(
        run.join("approved-scenarios-v2.json"),
        serde_json::to_vec(&record).unwrap(),
    )
    .unwrap();
}
