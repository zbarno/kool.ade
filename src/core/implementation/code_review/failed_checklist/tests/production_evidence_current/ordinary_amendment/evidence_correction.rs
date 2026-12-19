use crate::artifacts::planning_store::PlanningStore;
use crate::core::{
    implementation,
    lifecycle::{LifecycleStore, TaskRecord},
    planning_work::{
        self, CodeReviewDispositionStatusV1, CodeReviewFindingDispositionV1, Work, WorkKind,
        WorkStatus,
    },
};
use std::path::Path;

pub(super) fn assert_adoption_after_alias_rejection(
    store: &PlanningStore,
    repository_root: &Path,
    ticket: &str,
    task: &TaskRecord,
    evidence: &crate::core::implementation::code_review::failed_checklist::FailedChecklistEvidence,
) {
    assert!(!evidence.alias_proofs.is_empty());
    let planning_item_uid = task.planning_item_uid.as_deref().unwrap();
    let summary = implementation::manager_findings_for_task(&store.root, ticket, planning_item_uid)
        .unwrap()
        .unwrap();
    let receipt_binding = implementation::receipt_binding(&summary);
    let blockers = summary
        .findings
        .iter()
        .filter(|finding| {
            finding.scope == Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking)
        })
        .collect::<Vec<_>>();
    assert!(!blockers.is_empty());

    let documents = crate::artifacts::task_docs::load_board(
        store,
        &crate::artifacts::task_docs::load_workflow(store).unwrap(),
    );
    let owner_uid = documents
        .iter()
        .find(|document| document.path == ticket)
        .and_then(|document| document.metadata.as_ref())
        .and_then(|metadata| metadata.task_intent_uid.clone())
        .unwrap();
    let owner = planning_work::load(store)
        .unwrap()
        .into_iter()
        .find(|work| work.uid == owner_uid)
        .unwrap();
    let mut work = planning_work::load(store).unwrap();
    for finding in &blockers {
        let mut disposition = Work::new(
            format!("review:{}", finding.id),
            format!("Repair finding {}", finding.id),
            finding.proposed_correction.clone(),
            "Synthetic persisted assignment for the second blocking review".into(),
        );
        disposition.uid = uuid::Uuid::new_v4().hyphenated().to_string();
        disposition.kind = WorkKind::CodeReviewDisposition;
        disposition.status = WorkStatus::NeedsAttention;
        disposition.parent_uid = Some(planning_item_uid.to_owned());
        disposition.task_intent_uid = Some(owner_uid.clone());
        disposition.task_intent_cycle_uid = owner.task_intent_cycle_uid.clone();
        disposition.feature_uid = Some(task.feature_uid.clone());
        disposition.code_review_disposition = Some(CodeReviewFindingDispositionV1 {
            finding_id: finding.id.clone(),
            subject_hash: summary.subject_hash.clone(),
            scope: finding.scope,
            finding_fingerprint: Some(implementation::finding_fingerprint(finding)),
            occurrence_count: 1,
            arbitration_attempts: 0,
            status: CodeReviewDispositionStatusV1::AssignedRepair,
            decision_reason: "Synthetic precise repair rationale".into(),
            owner_work_id: disposition.uid.clone(),
            evidence_ref: super::super::finding_evidence_ref(store, &summary, finding),
            receipt_binding: Some(receipt_binding.clone()),
        });
        work.push(disposition);
    }
    planning_work::save(store, &work).unwrap();

    let mut project = crate::app::session::test_support::project_from_store(repository_root, store);
    project.task_documents = documents;
    project.planning_work = planning_work::load(store).unwrap();
    project.implementation_states =
        implementation::load_board_states_with_store(repository_root, store);
    let (_, _, current_ids) =
        crate::app::root::current_blocking_scope_for_test(&project, task).unwrap();
    let mut expected_ids = blockers
        .iter()
        .map(|finding| finding.id.clone())
        .collect::<Vec<_>>();
    expected_ids.sort();
    let mut current_ids = current_ids;
    current_ids.sort();
    assert_eq!(current_ids, expected_ids);

    crate::app::root::adopt_failed_checklist_for_test(&mut project, ticket, task);

    let reloaded_store = PlanningStore::new(
        store.project_id,
        store.root.clone(),
        crate::artifacts::planning_store::StoreMode::ManagedLocal,
    );
    let reloaded_task = LifecycleStore::new(&reloaded_store)
        .task_for_planning_item(planning_item_uid)
        .unwrap()
        .unwrap();
    let failed = reloaded_task
        .corrective_plan
        .as_ref()
        .unwrap()
        .failed_checklist
        .as_ref()
        .unwrap();
    assert!(failed.prior_plan.failed_checklist.is_some());
    assert_eq!(
        failed.prior_plan.as_ref(),
        task.corrective_plan.as_ref().unwrap()
    );
    assert_eq!(reloaded_task.review_history.len(), 14);
    assert!(reloaded_task.consolidated_repair.as_ref().unwrap().consumed);
    assert!(
        reloaded_task.corrective_plan.as_ref().unwrap().items[0]
            .instruction
            .contains("require-new-rust-tests")
    );
    assert!(
        reloaded_task
            .corrective_plan
            .as_ref()
            .unwrap()
            .items
            .iter()
            .all(|item| {
                item.instruction
                    .contains("require-source-change=src/example.rs")
                    && item.instruction.contains("require-new-rust-test=")
                    && item
                        .instruction
                        .contains("require-test-calls=normalize,second_call")
                    && !item.instruction.contains("require-test-name")
            })
    );

    let state_dir =
        implementation::state_dir_for_task(&reloaded_store.root, ticket, Some(planning_item_uid))
            .unwrap();
    super::super::post_claim::assert_dispatch_authorized(&reloaded_store, &state_dir, task);
    assert_eq!(reloaded_task.review_history, task.review_history);
}
