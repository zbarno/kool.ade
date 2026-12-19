use crate::{
    artifacts::planning_store::{PlanningStore, StoreMode},
    core::{implementation, lifecycle::LifecycleStore, planning_work},
    ui::task_detail::{
        CorrectivePlanAdoptionBinding, FailedChecklistItemView, FailedChecklistView,
    },
};

#[path = "failed_checklist_adoption/evidence_correction.rs"]
mod evidence_correction;

pub(crate) fn adopt_failed_checklist_for_test(
    project: &mut crate::app::session::Project,
    ticket: &str,
    task: &crate::core::lifecycle::TaskRecord,
) {
    let store = project.state.planning_store.clone();
    let planning_item_uid = task.planning_item_uid.as_deref().unwrap();
    let prior_plan = task.corrective_plan.as_ref().unwrap().clone();
    let evidence = implementation::failed_checklist_evidence(&store, ticket, task).unwrap();
    let evidence_correction = prior_plan.failed_checklist.is_some();
    let (_, review, blocking_finding_ids) = super::validated_blocking_scope(project, task).unwrap();
    let items = prior_plan
        .items
        .iter()
        .map(|prior| {
            let mut finding_ids = evidence
                .pairs
                .iter()
                .filter(|(_, item_uid)| item_uid == &prior.item_uid)
                .map(|(finding_id, _)| finding_id.clone())
                .collect::<Vec<_>>();
            finding_ids.sort();
            FailedChecklistItemView {
                prior_item_uid: prior.item_uid.clone(),
                instruction: prior.instruction.clone(),
                finding_ids,
            }
        })
        .collect();
    let binding = CorrectivePlanAdoptionBinding {
        task_uid: task.task_uid.clone(),
        planning_item_uid: planning_item_uid.to_owned(),
        task_revision: task.revision,
        rejected_head_sha: task.reviewed_code_head_sha.clone().unwrap(),
        rejected_diff_sha256: task.implementation_sha256.clone().unwrap(),
        rejected_subject_sha256: task.reviewed_code_subject_sha256.clone().unwrap(),
        rejected_receipt_uid: review.receipt_uid,
        blocking_finding_ids,
        failed_checklist: Some(FailedChecklistView {
            prior_decision_uid: prior_plan.decision_uid.clone(),
            review_sha256: evidence.review_sha256,
            evidence_correction,
            alias_proofs: if evidence_correction {
                evidence
                    .alias_proofs
                    .iter()
                    .map(
                        |proof| crate::ui::task_detail::FailedChecklistAliasProofView {
                            item_index: proof.item_index,
                            item_uid: proof.item_uid.clone(),
                            changed_path: proof.changed_path.clone(),
                            test_name: proof.test_name.clone(),
                            source_blob_sha256: proof.source_blob_sha256.clone(),
                        },
                    )
                    .collect()
            } else {
                Vec::new()
            },
            items,
        }),
    };
    let instructions = evidence_correction::instructions(evidence_correction);

    let owner_uid = project
        .task_documents
        .iter()
        .find(|document| document.path == ticket)
        .and_then(|document| document.metadata.as_ref())
        .and_then(|metadata| metadata.task_intent_uid.clone())
        .unwrap();
    let before_work = planning_work::load(&store).unwrap();
    let before_task = LifecycleStore::new(&store)
        .task_for_planning_item(planning_item_uid)
        .unwrap()
        .unwrap();
    let mut duplicate_binding = binding.clone();
    let duplicated_item = duplicate_binding
        .failed_checklist
        .as_mut()
        .unwrap()
        .items
        .iter_mut()
        .find(|item| !item.finding_ids.is_empty())
        .unwrap();
    duplicated_item
        .finding_ids
        .push(duplicated_item.finding_ids[0].clone());
    assert!(
        super::corrective_plan::adopt(project, ticket, &duplicate_binding, &instructions).is_err()
    );
    assert_eq!(
        serde_json::to_value(planning_work::load(&store).unwrap()).unwrap(),
        serde_json::to_value(&before_work).unwrap()
    );
    let after_rejection = LifecycleStore::new(&store)
        .task_for_planning_item(planning_item_uid)
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(&after_rejection).unwrap(),
        serde_json::to_value(&before_task).unwrap()
    );

    if evidence_correction {
        evidence_correction::assert_mismatched_proof_refused(
            project,
            ticket,
            &binding,
            &instructions,
            &store,
            planning_item_uid,
            (&before_work, &before_task),
        );
    }

    super::corrective_plan::adopt(project, ticket, &binding, &instructions).unwrap();

    let reloaded_store = PlanningStore::new(
        store.project_id,
        store.root.clone(),
        StoreMode::ManagedLocal,
    );
    let reloaded_work = planning_work::load(&reloaded_store).unwrap();
    let owner = reloaded_work
        .iter()
        .find(|work| work.uid == owner_uid)
        .unwrap();
    let expected_decision_count = 3 + usize::from(evidence_correction);
    assert_eq!(owner.task_decisions.len(), expected_decision_count);
    let decision_uids = owner
        .task_decisions
        .iter()
        .map(|decision| decision.decision_uid.as_str())
        .collect::<std::collections::HashSet<_>>();
    let receipt_uids = owner
        .task_decisions
        .iter()
        .map(|decision| decision.authorization_receipt.receipt_uid.as_str())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(decision_uids.len(), expected_decision_count);
    assert_eq!(receipt_uids.len(), expected_decision_count);
    assert!(owner.task_decisions.iter().all(|decision| {
        decision.validate().is_ok() && decision.authority == crate::core::lifecycle::GateActor::User
    }));

    let reloaded_task = LifecycleStore::new(&reloaded_store)
        .task_for_planning_item(planning_item_uid)
        .unwrap()
        .unwrap();
    assert_eq!(
        reloaded_task.phase,
        crate::core::lifecycle::TaskPhase::Repairing
    );
    assert_eq!(reloaded_task.review_history, before_task.review_history);
    let grant = reloaded_task.consolidated_repair.as_ref().unwrap();
    assert!(!grant.consumed);
    assert!(grant.corrective_plan.is_some());
    let amended = reloaded_task.corrective_plan.as_ref().unwrap();
    let failed = amended.failed_checklist.as_ref().unwrap();
    assert_eq!(failed.prior_plan.as_ref(), &prior_plan);
    assert_eq!(
        failed.revised_decision_uid,
        owner.task_decisions.last().unwrap().decision_uid
    );
    assert_eq!(grant.direction_decision_uid, failed.revised_decision_uid);
    assert_eq!(amended.items.len(), 2);
    assert!(amended.items.iter().all(|item| {
        item.instruction
            .contains("require-source-change=src/example.rs")
    }));
    let test_names = amended
        .items
        .iter()
        .filter_map(|item| {
            item.instruction
                .split_whitespace()
                .find_map(|token| token.strip_prefix("require-new-rust-test="))
        })
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(test_names.len(), 2);

    let repository_root = project.state.repo_root.clone();
    let mut project =
        crate::app::session::test_support::project_from_store(&repository_root, &reloaded_store);
    let workflow = crate::artifacts::task_docs::load_workflow(&reloaded_store).unwrap();
    project.task_documents = crate::artifacts::task_docs::load_board(&reloaded_store, &workflow);
    project.planning_work = planning_work::load(&reloaded_store).unwrap();
    project.implementation_states =
        implementation::load_board_states_with_store(&repository_root, &reloaded_store);
    assert!(
        project
            .implementation_states
            .get(ticket)
            .unwrap()
            .manager_repair_context
            .is_none()
    );
    let batch_ids = grant
        .blocking_finding_ids
        .iter()
        .collect::<std::collections::HashSet<_>>();
    let expected_work_ids = project
        .planning_work
        .iter()
        .filter(|work| {
            work.parent_uid.as_deref() == Some(planning_item_uid)
                && work.code_review_disposition.as_ref().is_some_and(|disposition| {
                    disposition.subject_hash == grant.review_subject_sha256
                        && batch_ids.contains(&disposition.finding_id)
                        && disposition.status
                            == crate::core::planning_work::CodeReviewDispositionStatusV1::AssignedRepair
                })
        })
        .map(|work| work.uid.clone())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(expected_work_ids.len(), batch_ids.len());

    let (dispatched_ticket, dispatched_work_id) =
        crate::app::manager::next_code_review_repair(&mut project).unwrap();
    assert_eq!(dispatched_ticket, ticket);
    assert!(expected_work_ids.contains(&dispatched_work_id));

    let lifecycle = LifecycleStore::new(&reloaded_store);
    let after_dispatch = lifecycle
        .task_for_planning_item(planning_item_uid)
        .unwrap()
        .unwrap();
    let consumed_grant = after_dispatch.consolidated_repair.as_ref().unwrap();
    assert!(consumed_grant.consumed);
    assert_eq!(
        consumed_grant.review_subject_sha256,
        binding.rejected_subject_sha256
    );
    assert_eq!(
        consumed_grant.direction_decision_uid,
        failed.revised_decision_uid
    );
    assert_eq!(
        consumed_grant.blocking_finding_ids,
        grant.blocking_finding_ids
    );
    let adopted_plan = after_dispatch.corrective_plan.as_ref().unwrap();
    let failed = adopted_plan.failed_checklist.as_ref().unwrap();
    assert_eq!(failed.rejected_head_sha, binding.rejected_head_sha);
    assert_eq!(failed.rejected_diff_sha256, binding.rejected_diff_sha256);
    assert_eq!(
        failed.rejected_subject_sha256,
        binding.rejected_subject_sha256
    );
    assert_eq!(failed.rejected_receipt_uid, binding.rejected_receipt_uid);
    assert_eq!(failed.prior_plan.as_ref(), &prior_plan);
    assert_eq!(after_dispatch.review_history, before_task.review_history);
    assert_eq!(
        after_dispatch.code_review.as_ref().unwrap().decision,
        crate::core::lifecycle::GateDecision::ChangesRequested
    );

    let before_duplicate = after_dispatch.clone();
    let duplicate_claim = crate::core::lifecycle::TaskEvent::ConsolidatedRepairDispatchClaimed {
        review_subject_sha256: consumed_grant.review_subject_sha256.clone(),
        reviewed_head_sha: consumed_grant.reviewed_head_sha.clone(),
        blocking_finding_ids: consumed_grant.blocking_finding_ids.clone(),
    };
    assert!(
        lifecycle
            .apply_task_event(
                &after_dispatch.task_uid,
                after_dispatch.revision,
                &uuid::Uuid::new_v4().hyphenated().to_string(),
                duplicate_claim,
            )
            .is_err()
    );
    let after_duplicate = lifecycle
        .task_for_planning_item(planning_item_uid)
        .unwrap()
        .unwrap();
    assert_eq!(after_duplicate, before_duplicate);
    assert_eq!(
        after_duplicate.consolidated_repair,
        before_duplicate.consolidated_repair
    );
}
