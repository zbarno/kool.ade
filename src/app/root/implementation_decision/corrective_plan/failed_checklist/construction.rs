use super::super::hash;

mod decisions;
mod evidence_correction;

pub(super) use decisions::{amended_plan, make_decision};
pub(super) use evidence_correction::{
    exact_alias_proofs_match, validate_evidence_correction_contract,
};

pub(super) fn same_unique_ids(left: &[String], right: &[String]) -> bool {
    fn canonical(ids: &[String]) -> Option<Vec<&str>> {
        let mut ids = ids.iter().map(String::as_str).collect::<Vec<_>>();
        ids.sort_unstable();
        (!ids.windows(2).any(|pair| pair[0] == pair[1])).then_some(ids)
    }

    canonical(left)
        .zip(canonical(right))
        .is_some_and(|(left, right)| left == right)
}

pub(super) fn unique_binding_finding_ids(
    bindings: &[crate::core::lifecycle::FailedChecklistFindingBindingV1],
) -> Vec<String> {
    let mut finding_ids = bindings
        .iter()
        .map(|binding| binding.finding_id.clone())
        .collect::<Vec<_>>();
    finding_ids.sort();
    finding_ids.dedup();
    finding_ids
}

pub(super) fn exact_evidence_pairs_match(
    evidence_pairs: &[(String, String)],
    bindings: &[crate::core::lifecycle::FailedChecklistFindingBindingV1],
) -> bool {
    let mut evidence_pairs = evidence_pairs.to_vec();
    evidence_pairs.sort();
    if evidence_pairs.windows(2).any(|pair| pair[0] == pair[1]) {
        return false;
    }
    let mut binding_pairs = bindings
        .iter()
        .map(|binding| (binding.finding_id.clone(), binding.prior_item_uid.clone()))
        .collect::<Vec<_>>();
    binding_pairs.sort();
    evidence_pairs == binding_pairs
}

pub(super) fn revised_instruction_set(instructions: &[String]) -> anyhow::Result<Vec<String>> {
    crate::core::lifecycle::CorrectivePlanItemV1::direction_text(instructions)?;
    let marker_count = instructions
        .iter()
        .flat_map(|instruction| instruction.split_whitespace())
        .filter(|token| *token == "require-new-rust-tests")
        .count();
    anyhow::ensure!(
        marker_count == 1
            && instructions.first().is_some_and(|first| {
                first
                    .split_whitespace()
                    .filter(|token| *token == "require-new-rust-tests")
                    .count()
                    == 1
            }),
        "The revised direction must contain exactly one require-new-rust-tests marker in its first instruction."
    );
    Ok(instructions.to_vec())
}

pub(super) fn current_binding_matches(
    task: &crate::core::lifecycle::TaskRecord,
    planning_item_uid: &str,
    binding: &crate::ui::task_detail::CorrectivePlanAdoptionBinding,
    summary: &crate::core::implementation::ManagerCodeReviewFindings,
    review: &crate::core::lifecycle::GateReceipt,
    blockers: &[String],
) -> bool {
    let Some(plan) = task.corrective_plan.as_ref() else {
        return false;
    };
    let Some(grant) = task.consolidated_repair.as_ref() else {
        return false;
    };
    task.validate().is_ok()
        && task.phase == crate::core::lifecycle::TaskPhase::Repairing
        && task.task_uid == binding.task_uid
        && task.planning_item_uid.as_deref() == Some(planning_item_uid)
        && planning_item_uid == binding.planning_item_uid
        && task.revision == binding.task_revision
        && task.reviewed_code_head_sha.as_deref() == Some(binding.rejected_head_sha.as_str())
        && task.implementation_sha256.as_deref() == Some(binding.rejected_diff_sha256.as_str())
        && task.reviewed_code_subject_sha256.as_deref()
            == Some(binding.rejected_subject_sha256.as_str())
        && task
            .code_review
            .as_ref()
            .is_some_and(|current| current == review)
        && summary.head_sha == binding.rejected_head_sha
        && summary.diff_hash == binding.rejected_diff_sha256
        && summary.subject_hash == binding.rejected_subject_sha256
        && review.receipt_uid == binding.rejected_receipt_uid
        && same_unique_ids(blockers, &binding.blocking_finding_ids)
        && (plan.failed_checklist.is_none()
            || binding
                .failed_checklist
                .as_ref()
                .is_some_and(|view| view.evidence_correction)
                && plan
                    .failed_checklist
                    .as_ref()
                    .is_some_and(|failed| failed.prior_plan.failed_checklist.is_none()))
        && grant.consumed
        && grant.corrective_plan.is_some()
        && task.review_history.len() == task.max_review_history()
        && task.review_history.last() == Some(review)
        && review.actor == crate::core::lifecycle::GateActor::IndependentReviewer
        && review.decision == crate::core::lifecycle::GateDecision::ChangesRequested
        && review.subject_uid == task.task_uid
        && review.validate().is_ok()
}

pub(super) fn exact_bindings(
    view: &crate::ui::task_detail::FailedChecklistView,
    prior_plan: &crate::core::lifecycle::CorrectivePlanV1,
) -> anyhow::Result<Vec<crate::core::lifecycle::FailedChecklistFindingBindingV1>> {
    anyhow::ensure!(
        view.prior_decision_uid == prior_plan.decision_uid
            && view.items.len() == prior_plan.items.len()
            && view
                .items
                .iter()
                .zip(&prior_plan.items)
                .all(|(view, prior)| {
                    view.prior_item_uid == prior.item_uid && view.instruction == prior.instruction
                }),
        "The failed checklist no longer matches the adopted plan. Refresh Task Details."
    );
    let mut bindings = view
        .items
        .iter()
        .enumerate()
        .flat_map(|(index, item)| {
            item.finding_ids.iter().map(move |finding_id| {
                crate::core::lifecycle::FailedChecklistFindingBindingV1 {
                    finding_id: finding_id.clone(),
                    prior_item_index: index as u8,
                    prior_item_uid: item.prior_item_uid.clone(),
                }
            })
        })
        .collect::<Vec<_>>();
    bindings.sort_by(|left, right| {
        (left.prior_item_index, &left.finding_id).cmp(&(right.prior_item_index, &right.finding_id))
    });
    anyhow::ensure!(
        !bindings.is_empty()
            && bindings.windows(2).all(|pair| {
                (pair[0].prior_item_index, &pair[0].finding_id)
                    < (pair[1].prior_item_index, &pair[1].finding_id)
            }),
        "The failed checklist binding contains duplicate or missing findings."
    );
    Ok(bindings)
}

pub(super) fn prior_direction_matches(
    task: &crate::core::lifecycle::TaskRecord,
    plan: &crate::core::lifecycle::CorrectivePlanV1,
    direction: &crate::core::planning_work::TaskDecisionRecordV1,
) -> bool {
    let Some(grant) = task.consolidated_repair.as_ref() else {
        return false;
    };
    direction.validate().is_ok()
        && direction.status == crate::core::planning_work::TaskDecisionStatusV1::Active
        && direction.decision_uid == plan.decision_uid
        && direction.task_uid == task.task_uid
        && direction.created_revision == grant.direction_revision
        && direction.created_at_unix_ms == grant.direction_created_at_unix_ms
        && direction.task_spec_sha256 == plan.task_spec_sha256
        && direction.approved_plan_sha256 == plan.approved_plan_sha256
        && direction.source_message_id == plan.source_message_id
        && direction.source_context_sha256 == plan.source_context_sha256
        && direction.authorization_receipt.subject_sha256 == plan.direction_sha256
        && crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(
            &direction.decision_uid,
            &direction.text,
        )
        .is_ok_and(|items| items == plan.items)
}

pub(super) fn amended_authorization(
    task: &crate::core::lifecycle::TaskRecord,
    prior_grant: &crate::core::lifecycle::ConsolidatedRepairAuthorizationV1,
    decision: &crate::core::planning_work::TaskDecisionRecordV1,
    review: &crate::core::lifecycle::GateReceipt,
    summary: &crate::core::implementation::ManagerCodeReviewFindings,
    blockers: Vec<String>,
    plan: &crate::core::lifecycle::CorrectivePlanV1,
) -> anyhow::Result<crate::core::lifecycle::ConsolidatedRepairAuthorizationV1> {
    let prior_grant_sha256 = hash(&serde_json::to_vec(prior_grant)?);
    let review_history_sha256 = hash(&serde_json::to_vec(&task.review_history)?);
    let plan_items_sha256 =
        crate::core::lifecycle::plan_items_sha256(&plan.items, plan.failed_checklist.as_deref())
            .ok_or_else(|| {
                anyhow::anyhow!("The amended corrective checklist digest is unavailable.")
            })?;
    Ok(crate::core::lifecycle::ConsolidatedRepairAuthorizationV1 {
        task_uid: task.task_uid.clone(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        source_message_id: decision.source_message_id.clone(),
        source_context_sha256: decision.source_context_sha256.clone(),
        direction_decision_uid: decision.decision_uid.clone(),
        direction_revision: decision.created_revision,
        direction_created_at_unix_ms: decision.created_at_unix_ms,
        direction_sha256: decision.authorization_receipt.subject_sha256.clone(),
        review_receipt_uid: review.receipt_uid.clone(),
        review_subject_sha256: summary.subject_hash.clone(),
        review_diff_sha256: summary.diff_hash.clone(),
        reviewed_head_sha: summary.head_sha.clone(),
        blocking_finding_ids: blockers,
        authorized_at_revision: task.revision,
        consumed: false,
        prior_review_bindings: plan.prior_review_bindings.clone(),
        corrective_plan: Some(Box::new(crate::core::lifecycle::CorrectivePlanAnchorV1 {
            task_spec_sha256: plan.task_spec_sha256.clone(),
            prior_grant_decision_uid: prior_grant.direction_decision_uid.clone(),
            prior_grant_sha256,
            review_history_sha256,
            review_history_revision: task.revision,
            plan_items_sha256,
        })),
    })
}

#[cfg(test)]
mod tests;
