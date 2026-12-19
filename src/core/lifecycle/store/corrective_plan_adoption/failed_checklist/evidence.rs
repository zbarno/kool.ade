use crate::{
    artifacts::{
        planning_store::{PlanningStore, RecordRevisionCheck, StoreError, paths},
        task_docs,
    },
    core::{
        implementation::{self, ManagerCodeReviewFindings},
        lifecycle::{CorrectivePlanV1, FailedChecklistFindingBindingV1, TaskRecord},
        planning_work::{CodeReviewDispositionStatusV1, Work, WorkKind, WorkStatus},
    },
};
pub(super) mod alias_proof;

pub(super) fn evidence_pairs(
    pairs: &[(String, String)],
    prior_plan: &CorrectivePlanV1,
) -> Result<Vec<FailedChecklistFindingBindingV1>, StoreError> {
    let mut bindings = pairs
        .iter()
        .map(|(finding_id, item_uid)| {
            let matches = prior_plan
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| item.item_uid == *item_uid)
                .collect::<Vec<_>>();
            if matches.len() != 1 {
                return Err(invalid("review evidence has an unknown checklist item"));
            }
            Ok(FailedChecklistFindingBindingV1 {
                finding_id: finding_id.clone(),
                prior_item_index: matches[0].0 as u8,
                prior_item_uid: item_uid.clone(),
            })
        })
        .collect::<Result<Vec<_>, StoreError>>()?;
    bindings.sort_by(|left, right| {
        (left.prior_item_index, &left.finding_id).cmp(&(right.prior_item_index, &right.finding_id))
    });
    Ok(bindings)
}

pub(super) fn validate_current_findings(
    summary: &ManagerCodeReviewFindings,
    proposal: &CorrectivePlanV1,
    task: &TaskRecord,
    planning_item_uid: &str,
) -> Result<(), StoreError> {
    let failed = proposal
        .failed_checklist
        .as_deref()
        .ok_or_else(|| invalid("current failed-review proposal is missing"))?;
    let review = task
        .code_review
        .as_ref()
        .ok_or_else(|| invalid("current independent rejection is missing"))?;
    let all_ids = summary
        .findings
        .iter()
        .map(|finding| finding.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let blocking = summary
        .findings
        .iter()
        .filter(|finding| {
            finding.scope == Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking)
        })
        .map(|finding| finding.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let failed_blocking = failed
        .blocking_finding_ids
        .iter()
        .map(String::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    let proposal_blocking = proposal
        .blocking_finding_ids
        .iter()
        .map(String::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    if summary.pass
        || summary.task_uid != planning_item_uid
        || all_ids.len() != summary.findings.len()
        || blocking.len()
            != summary
                .findings
                .iter()
                .filter(|finding| {
                    finding.scope == Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking)
                })
                .count()
        || failed_blocking.len() != failed.blocking_finding_ids.len()
        || proposal_blocking.len() != proposal.blocking_finding_ids.len()
        || summary.subject_hash != failed.rejected_subject_sha256
        || summary.diff_hash != failed.rejected_diff_sha256
        || summary.head_sha != failed.rejected_head_sha
        || blocking != failed_blocking
        || blocking != proposal_blocking
        || proposal.rejected_subject_sha256 != failed.rejected_subject_sha256
        || proposal.rejected_diff_sha256 != failed.rejected_diff_sha256
        || proposal.rejected_head_sha != failed.rejected_head_sha
        || proposal.rejected_receipt_uid != failed.rejected_receipt_uid
        || proposal.rejected_receipt_uid != review.receipt_uid
        || task.reviewed_code_head_sha.as_deref() != Some(failed.rejected_head_sha.as_str())
        || task.reviewed_code_subject_sha256.as_deref()
            != Some(failed.rejected_subject_sha256.as_str())
        || review.actor != crate::core::lifecycle::GateActor::IndependentReviewer
        || review.decision != crate::core::lifecycle::GateDecision::ChangesRequested
        || review.subject_uid != task.task_uid
        || review.subject_sha256 != failed.rejected_diff_sha256
    {
        return Err(invalid(
            "current blocking findings do not match the proposed failed review",
        ));
    }
    Ok(())
}

pub(super) fn validate_disposition_work(
    store: &PlanningStore,
    work: &[Work],
    root_uid: &str,
    task: &TaskRecord,
    planning_item_uid: &str,
    summary: &ManagerCodeReviewFindings,
    pairs: &[FailedChecklistFindingBindingV1],
) -> Result<Vec<RecordRevisionCheck>, StoreError> {
    let receipt_binding = implementation::receipt_binding(summary);
    let blocking_findings = summary
        .findings
        .iter()
        .filter(|finding| {
            finding.scope == Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking)
        })
        .collect::<Vec<_>>();
    let expected_ids = blocking_findings
        .iter()
        .map(|finding| finding.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    if expected_ids.len() != blocking_findings.len() {
        return Err(invalid(
            "current blocking finding identities are duplicated",
        ));
    }
    let pair_ids = pairs
        .iter()
        .map(|pair| pair.finding_id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    if expected_ids != pair_ids {
        return Err(invalid(
            "review evidence does not cover the exact blocking finding set",
        ));
    }
    let scoped = work
        .iter()
        .filter_map(|item| {
            let disposition = item.code_review_disposition.as_ref()?;
            (item.parent_uid.as_deref() == Some(planning_item_uid)
                && disposition.subject_hash == summary.subject_hash
                && disposition.scope
                    == Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking)
                && expected_ids.contains(disposition.finding_id.as_str()))
            .then_some((item, disposition))
        })
        .collect::<Vec<_>>();
    let roots = work
        .iter()
        .filter(|item| {
            item.uid == root_uid
                && item.parent_uid.is_none()
                && item.kind.starts_task_intent()
                && item.task_intent_root_uid() == Some(root_uid)
        })
        .collect::<Vec<_>>();
    if roots.len() != 1 {
        return Err(invalid("blocking finding TaskIntent owner is stale"));
    }
    let root_cycle_uid = roots[0].task_intent_cycle_uid.as_deref();
    if scoped.len() != expected_ids.len() {
        return Err(invalid(
            "blocking finding dispositions are missing or ambiguous",
        ));
    }
    let mut checks = Vec::with_capacity(expected_ids.len());
    for finding_id in expected_ids {
        let matches = scoped
            .iter()
            .filter(|(_, disposition)| disposition.finding_id == finding_id)
            .collect::<Vec<_>>();
        if matches.len() != 1 {
            return Err(invalid(
                "blocking finding disposition is missing or ambiguous",
            ));
        }
        let (item, disposition) = matches[0];
        let finding = blocking_findings
            .iter()
            .find(|finding| finding.id == finding_id)
            .expect("expected ID came from summary");
        if item.kind != WorkKind::CodeReviewDisposition
            || item.parent_uid.as_deref() != Some(planning_item_uid)
            || item.task_intent_uid.as_deref() != Some(root_uid)
            || !disposition_cycle_matches(item.task_intent_cycle_uid.as_deref(), root_cycle_uid)
            || item.feature_uid.as_deref() != Some(task.feature_uid.as_str())
            || item.status != WorkStatus::NeedsAttention
            || disposition.owner_work_id != item.uid
            || disposition.status != CodeReviewDispositionStatusV1::AssignedRepair
            || disposition.scope != Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking)
            || disposition.finding_fingerprint.as_deref()
                != Some(implementation::finding_fingerprint(finding).as_str())
            || disposition.evidence_ref
                != super::dispatch::finding_evidence_id(store, summary, finding)
            || disposition.receipt_binding.as_deref() != Some(receipt_binding.as_str())
        {
            return Err(invalid("blocking finding disposition is stale or misbound"));
        }
        if item.record_revision == 0 {
            return Err(invalid(
                "blocking finding disposition is not a persisted record",
            ));
        }
        checks.push(RecordRevisionCheck {
            path: format!("{}/{}.json", paths::WORK_RECORDS, item.uid),
            expected_revision: item.record_revision,
        });
    }
    Ok(checks)
}

pub(super) fn disposition_cycle_matches(
    disposition_cycle_uid: Option<&str>,
    root_cycle_uid: Option<&str>,
) -> bool {
    disposition_cycle_uid == root_cycle_uid
}

#[cfg(test)]
#[path = "evidence_tests.rs"]
mod tests;

pub(super) fn validate_planning_document(
    store: &PlanningStore,
    work: &[Work],
    planning_item_uid: &str,
    task: &TaskRecord,
    root_uid: &str,
) -> Result<(), StoreError> {
    let workflow =
        task_docs::load_workflow(store).map_err(|_| invalid("planning workflow is unavailable"))?;
    let matches = task_docs::load_board(store, &workflow)
        .into_iter()
        .filter(|doc| {
            doc.metadata
                .as_ref()
                .is_some_and(|metadata| metadata.uid == planning_item_uid)
                || doc
                    .identity
                    .as_ref()
                    .is_some_and(|identity| identity.uid == planning_item_uid)
        })
        .collect::<Vec<_>>();
    if matches.len() != 1 {
        return Err(invalid("planning document is missing or ambiguous"));
    }
    let doc = &matches[0];
    let metadata = doc
        .metadata
        .as_ref()
        .ok_or_else(|| invalid("planning document metadata is missing"))?;
    let identity = doc
        .identity
        .as_ref()
        .ok_or_else(|| invalid("planning document identity is missing"))?;
    let roots = work
        .iter()
        .filter(|item| {
            item.uid == root_uid
                && item.parent_uid.is_none()
                && item.kind.starts_task_intent()
                && item.task_intent_root_uid() == Some(root_uid)
        })
        .collect::<Vec<_>>();
    if doc.metadata_error.is_some()
        || metadata.validate(Some(identity)).is_err()
        || metadata.uid != planning_item_uid
        || identity.uid != planning_item_uid
        || metadata.task_intent_uid.as_deref() != Some(root_uid)
        || roots.len() != 1
        || metadata.task_intent_cycle_uid != roots[0].task_intent_cycle_uid
        || task.planning_item_uid.as_deref() != Some(planning_item_uid)
    {
        return Err(invalid(
            "planning document is not bound to its TaskIntent root",
        ));
    }
    Ok(())
}

fn invalid(message: &str) -> StoreError {
    StoreError::MalformedState(message.to_owned())
}
