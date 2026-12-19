use super::super::consolidated_repair;
use crate::{app::session::Project, core::lifecycle::LifecycleStore};

struct DecisionInput<'a> {
    task: &'a crate::core::lifecycle::TaskRecord,
    owner: &'a crate::core::planning_work::Work,
    intent_uid: &'a str,
    cycle_uid: Option<String>,
    task_spec_sha256: &'a str,
    source_message_id: &'a str,
    source_context_sha256: &'a str,
    decision_uid: &'a str,
    text: &'a str,
    created_at_unix_ms: u64,
}

struct AmendedPlanInput<'a> {
    task: &'a crate::core::lifecycle::TaskRecord,
    prior: &'a crate::core::lifecycle::CorrectivePlanV1,
    decision: &'a crate::core::planning_work::TaskDecisionRecordV1,
    items: Vec<crate::core::lifecycle::CorrectivePlanItemV1>,
    grant: crate::core::lifecycle::ConsolidatedRepairAuthorizationV1,
    prior_review_bindings: Vec<crate::core::lifecycle::ConsolidatedRepairReviewBindingV1>,
    summary: &'a crate::core::implementation::ManagerCodeReviewFindings,
    review: &'a crate::core::lifecycle::GateReceipt,
    blockers: Vec<String>,
    failed: crate::core::lifecycle::FailedChecklistRemediationV1,
}

pub(super) fn adopt(
    project: &mut Project,
    ticket: &str,
    binding: &crate::ui::task_detail::CorrectivePlanAdoptionBinding,
    instructions: &[String],
) -> anyhow::Result<()> {
    let checklist = binding
        .failed_checklist
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("The failed checklist binding is missing."))?;
    let document = project
        .task_documents
        .iter()
        .find(|document| document.path == ticket)
        .ok_or_else(|| anyhow::anyhow!("The task document is missing."))?;
    let metadata = document
        .metadata
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("The task identity is missing."))?;
    anyhow::ensure!(
        metadata.uid == binding.planning_item_uid,
        "The task identity changed. Refresh Task Details."
    );
    let intent_uid = metadata
        .task_intent_uid
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("The current TaskIntent is missing."))?;
    let owner = crate::core::planning_work::load(&project.state.planning_store)?
        .into_iter()
        .find(|owner| owner.uid == intent_uid)
        .ok_or_else(|| anyhow::anyhow!("The current TaskIntent decision owner is missing."))?;
    anyhow::ensure!(
        owner.task_intent_root_uid() == Some(intent_uid)
            && owner.task_intent_cycle_uid.as_deref() == metadata.task_intent_cycle_uid.as_deref(),
        "The TaskIntent identity or cycle changed. Refresh Task Details."
    );
    let lifecycle = LifecycleStore::new(&project.state.planning_store);
    let task = lifecycle
        .task_for_planning_item(&metadata.uid)?
        .ok_or_else(|| anyhow::anyhow!("The durable lifecycle task is missing."))?;
    anyhow::ensure!(
        owner
            .feature_uid
            .as_deref()
            .is_none_or(|feature_uid| feature_uid == task.feature_uid),
        "The TaskIntent feature identity does not match the lifecycle task."
    );
    let (summary, review, current_blockers) =
        consolidated_repair::current_blocking_scope(project, &task)?;
    anyhow::ensure!(
        current_binding_matches(
            &task,
            &metadata.uid,
            binding,
            &summary,
            &review,
            &current_blockers
        ),
        "The failed-checklist binding is stale or no longer eligible. Refresh Task Details."
    );
    let prior_plan = task
        .corrective_plan
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("The adopted corrective checklist is missing."))?;
    validate_evidence_correction_contract(checklist, prior_plan, instructions)?;
    let revised_instructions = revised_instruction_set(instructions)?;
    let prior_direction = owner
        .task_decisions
        .iter()
        .find(|decision| decision.decision_uid == checklist.prior_decision_uid)
        .ok_or_else(|| anyhow::anyhow!("The original active checklist direction is missing."))?;
    anyhow::ensure!(
        prior_direction_matches(&task, prior_plan, prior_direction),
        "The original checklist direction is no longer active or does not match the adopted plan."
    );
    let evidence = crate::core::implementation::failed_checklist_evidence(
        &project.state.planning_store,
        ticket,
        &task,
    )?;
    anyhow::ensure!(
        exact_alias_proofs_match(checklist, &evidence.alias_proofs),
        "The direct-alias proof changed or is unavailable. Refresh Task Details."
    );
    let bindings = exact_bindings(checklist, prior_plan)?;
    anyhow::ensure!(
        evidence.review_sha256 == checklist.review_sha256
            && exact_evidence_pairs_match(&evidence.pairs, &bindings),
        "The independent checklist evidence changed. Refresh Task Details."
    );
    let binding_finding_ids = unique_binding_finding_ids(&bindings);
    anyhow::ensure!(
        same_unique_ids(&current_blockers, &binding_finding_ids),
        "The failed checklist findings do not match the current validated Manager blockers."
    );

    let decision_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    let revised_text = super::decision_text(&revised_instructions);
    anyhow::ensure!(
        revised_text.len() <= crate::core::planning_work::MAX_TASK_DECISION_BYTES,
        "The revised corrective checklist is too large to save safely."
    );
    let created_at_unix_ms = chrono::Utc::now().timestamp_millis().max(1) as u64;
    let source_message_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let source_context_sha256 = super::hash(
        format!(
            "Failed checklist decision for task {}; prior decision {}; rejected head {}; diff {}; subject {}; review receipt {}; review evidence {}; alias proof digest {}; findings: {}",
            task.task_uid,
            checklist.prior_decision_uid,
            summary.head_sha,
            summary.diff_hash,
            summary.subject_hash,
            review.receipt_uid,
            evidence.review_sha256,
            super::hash(&serde_json::to_vec(
                &evidence
                    .alias_proofs
                    .iter()
                    .map(|proof| (
                        proof.item_index,
                        proof.item_uid.as_str(),
                        proof.changed_path.as_str(),
                        proof.test_name.as_str(),
                        proof.source_blob_sha256.as_str(),
                    ))
                    .collect::<Vec<_>>(),
            )?),
            current_blockers.join(", ")
        )
        .as_bytes(),
    );
    let task_spec_sha256 = task
        .task_spec_sha256
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("The validated task contract is missing."))?
        .to_owned();
    let decision = make_decision(DecisionInput {
        task: &task,
        owner: &owner,
        intent_uid,
        cycle_uid: metadata.task_intent_cycle_uid.clone(),
        task_spec_sha256: &task_spec_sha256,
        source_message_id: &source_message_id,
        source_context_sha256: &source_context_sha256,
        decision_uid: &decision_uid,
        text: &revised_text,
        created_at_unix_ms,
    })?;
    let plan_items = crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(
        &decision_uid,
        &revised_text,
    )?;
    let prior_grant = task
        .consolidated_repair
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("The prior bounded repair grant is missing."))?
        .clone();
    let mut prior_review_bindings = prior_grant.prior_review_bindings.clone();
    prior_review_bindings.push(crate::core::lifecycle::ConsolidatedRepairReviewBindingV1 {
        review_receipt_uid: prior_grant.review_receipt_uid.clone(),
        review_subject_sha256: prior_grant.review_subject_sha256.clone(),
        review_diff_sha256: prior_grant.review_diff_sha256.clone(),
        reviewed_head_sha: prior_grant.reviewed_head_sha.clone(),
    });
    let mut failed_indexes = bindings
        .iter()
        .map(|pair| pair.prior_item_index)
        .collect::<Vec<_>>();
    failed_indexes.sort_unstable();
    failed_indexes.dedup();
    let blocking_finding_ids = current_blockers;
    let failed = crate::core::lifecycle::FailedChecklistRemediationV1 {
        prior_plan: Box::new(prior_plan.clone()),
        prior_decision_uid: prior_plan.decision_uid.clone(),
        rejected_receipt_uid: review.receipt_uid.clone(),
        rejected_head_sha: summary.head_sha.clone(),
        rejected_diff_sha256: summary.diff_hash.clone(),
        rejected_subject_sha256: summary.subject_hash.clone(),
        blocking_finding_ids: blocking_finding_ids.clone(),
        review_receipt_sha256: evidence.review_sha256,
        revised_decision_uid: decision_uid.clone(),
        revised_direction_text: revised_text.clone(),
        prior_item_uids: prior_plan
            .items
            .iter()
            .map(|item| item.item_uid.clone())
            .collect(),
        failed_item_indexes: failed_indexes,
        bindings,
    };
    let plan = amended_plan(AmendedPlanInput {
        task: &task,
        prior: prior_plan,
        decision: &decision,
        items: plan_items,
        grant: prior_grant.clone(),
        prior_review_bindings: prior_review_bindings.clone(),
        summary: &summary,
        review: &review,
        blockers: blocking_finding_ids.clone(),
        failed,
    });
    let authorization = amended_authorization(
        &task,
        &prior_grant,
        &decision,
        &review,
        &summary,
        blocking_finding_ids,
        &plan,
    )?;
    let validated_pairs = plan
        .failed_checklist
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("The failed-checklist proposal is missing its binding."))?
        .bindings
        .clone();
    anyhow::ensure!(
        task.can_propose_failed_checklist_remediation(&plan, &validated_pairs, prior_direction),
        "The amended checklist is not authorized by the latest independent rejection."
    );
    lifecycle.adopt_failed_checklist_remediation(
        &task.task_uid,
        task.revision,
        &uuid::Uuid::new_v4().hyphenated().to_string(),
        ticket,
        decision,
        (Box::new(authorization), Box::new(plan)),
    )?;
    Ok(())
}

mod construction;
use construction::{
    amended_authorization, amended_plan, current_binding_matches, exact_alias_proofs_match,
    exact_bindings, exact_evidence_pairs_match, make_decision, prior_direction_matches,
    revised_instruction_set, same_unique_ids, unique_binding_finding_ids,
    validate_evidence_correction_contract,
};
