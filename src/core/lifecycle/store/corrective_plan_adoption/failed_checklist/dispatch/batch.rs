use crate::{
    artifacts::{
        planning_store::{PlanningStore, RecordRevisionCheck, StoreError, paths},
        task_docs,
    },
    core::{
        implementation::{self, ManagerRepairContextV1},
        lifecycle::TaskRecord,
        planning_work::{CodeReviewDispositionStatusV1, Work, WorkKind, WorkStatus},
    },
};
use sha2::Digest as _;
use std::collections::{BTreeMap, BTreeSet};
mod assignment;
mod finding_record;
use assignment::assignment_matches;
use finding_record::finding_record;

#[cfg(test)]
#[path = "batch_tests.rs"]
mod tests;

pub(super) fn validate_batch_context(
    store: &PlanningStore,
    work: &[Work],
    task: &TaskRecord,
    batch: BatchContext<'_>,
    allow_needs_attention: bool,
) -> Result<Vec<RecordRevisionCheck>, StoreError> {
    let BatchContext {
        planning_item_uid,
        context,
        receipt_binding,
        summary,
        blockers,
    } = batch;
    context
        .validate()
        .map_err(|_| invalid("Manager repair context is malformed"))?;
    let root_uid = context_root_uid(store, work, planning_item_uid, task)?;
    let root_cycle_uid = work
        .iter()
        .find(|root| {
            root.uid == root_uid
                && root.parent_uid.is_none()
                && root.kind.starts_task_intent()
                && root.task_intent_root_uid() == Some(root_uid.as_str())
        })
        .and_then(|root| root.task_intent_cycle_uid.as_deref());
    if context.task_uid != planning_item_uid
        || context.reviewed_subject_hash != summary.subject_hash
        || context.reviewed_head_sha != summary.head_sha
        || context.reviewed_receipt_binding.as_deref() != Some(receipt_binding)
    {
        return Err(invalid("Manager repair context is stale"));
    }
    let mut assignments = BTreeMap::new();
    assignments.insert(
        context.finding_id.clone(),
        (
            context.work_id.as_str(),
            context.finding_fingerprint.as_deref(),
            context.evidence_ref.as_str(),
            context.manager_reason.as_str(),
            context.finding_record.as_str(),
        ),
    );
    for finding in &context.code_review_findings {
        if assignments
            .insert(
                finding.finding_id.clone(),
                (
                    finding.work_id.as_str(),
                    Some(finding.finding_fingerprint.as_str()),
                    finding.evidence_ref.as_str(),
                    finding.manager_reason.as_str(),
                    finding.finding_record.as_str(),
                ),
            )
            .is_some()
        {
            return Err(invalid("Manager repair context duplicates a finding"));
        }
    }
    if assignments.len() != blockers.len() {
        return Err(invalid(
            "Manager repair context does not cover the exact blocker set",
        ));
    }
    let expected_work_ids = assignments
        .values()
        .map(|assignment| assignment.0)
        .collect::<BTreeSet<_>>();
    let blocking_ids = blockers
        .iter()
        .map(|finding| finding.id.as_str())
        .collect::<BTreeSet<_>>();
    let current_batch = work
        .iter()
        .filter(|item| {
            item.kind == WorkKind::CodeReviewDisposition
                && item.parent_uid.as_deref() == Some(planning_item_uid)
                && item
                    .code_review_disposition
                    .as_ref()
                    .is_some_and(|disposition| {
                        disposition.subject_hash == summary.subject_hash
                            && disposition.scope
                                == Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking)
                            && blocking_ids.contains(disposition.finding_id.as_str())
                    })
        })
        .map(|item| item.uid.as_str())
        .collect::<BTreeSet<_>>();
    if current_batch.len() != blockers.len() || current_batch != expected_work_ids {
        return Err(invalid(
            "current Manager repair batch is missing or ambiguous",
        ));
    }

    let mut checks = Vec::with_capacity(blockers.len());
    let mut seen_work = BTreeSet::new();
    for finding in blockers {
        let fingerprint = implementation::finding_fingerprint(finding);
        let evidence_ref = finding_evidence_id(store, summary, finding);
        let record = finding_record(summary, finding);
        let Some((work_id, context_fingerprint, context_evidence, reason, context_record)) =
            assignments.get(&finding.id)
        else {
            return Err(invalid(
                "Manager repair context is missing a current blocker",
            ));
        };
        let matching = work
            .iter()
            .filter(|item| item.uid == *work_id)
            .collect::<Vec<_>>();
        if matching.len() != 1 || !seen_work.insert((*work_id).to_owned()) {
            return Err(invalid(
                "Manager repair work assignment is missing or ambiguous",
            ));
        }
        let item = matching[0];
        let disposition = item
            .code_review_disposition
            .as_ref()
            .ok_or_else(|| invalid("Manager repair disposition is missing"))?;
        if item.kind != WorkKind::CodeReviewDisposition
            || item.parent_uid.as_deref() != Some(planning_item_uid)
            || item.task_intent_uid.as_deref() != Some(root_uid.as_str())
            || !super::super::evidence::disposition_cycle_matches(
                item.task_intent_cycle_uid.as_deref(),
                root_cycle_uid,
            )
            || item.feature_uid.as_deref() != Some(task.feature_uid.as_str())
            || work
                .iter()
                .find(|candidate| candidate.uid == root_uid)
                .and_then(|root| root.feature_uid.as_deref())
                != Some(task.feature_uid.as_str())
            || !work_status_matches(item.status, allow_needs_attention)
            || disposition.owner_work_id != item.uid
            || disposition.status != CodeReviewDispositionStatusV1::AssignedRepair
            || disposition.finding_id != finding.id
            || disposition.subject_hash != summary.subject_hash
            || disposition.finding_fingerprint.as_deref() != Some(fingerprint.as_str())
            || disposition.scope != Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking)
            || disposition.evidence_ref != evidence_ref
            || disposition.receipt_binding.as_deref() != Some(receipt_binding)
            || !assignment_matches(
                (
                    *context_fingerprint,
                    context_evidence,
                    reason,
                    context_record,
                ),
                &fingerprint,
                &evidence_ref,
                &disposition.decision_reason,
                &record,
            )
            || item.record_revision == 0
        {
            return Err(invalid("Manager repair batch is stale or misbound"));
        }
        checks.push(RecordRevisionCheck {
            path: format!("{}/{}.json", paths::WORK_RECORDS, item.uid),
            expected_revision: item.record_revision,
        });
    }
    Ok(checks)
}

fn work_status_matches(status: WorkStatus, allow_needs_attention: bool) -> bool {
    status == WorkStatus::InProgress
        || (allow_needs_attention && status == WorkStatus::NeedsAttention)
}

pub(super) struct BatchContext<'a> {
    pub(super) planning_item_uid: &'a str,
    pub(super) context: &'a ManagerRepairContextV1,
    pub(super) receipt_binding: &'a str,
    pub(super) summary: &'a implementation::ManagerCodeReviewFindings,
    pub(super) blockers: &'a [&'a crate::harness::prompt_catalog::ReviewFindingV1],
}

fn context_root_uid(
    store: &PlanningStore,
    work: &[Work],
    planning_item_uid: &str,
    task: &TaskRecord,
) -> Result<String, StoreError> {
    let workflow = task_docs::load_workflow(store)
        .map_err(|_| invalid("Manager repair planning workflow is unavailable"))?;
    let docs = task_docs::load_board(store, &workflow);
    let matches = docs
        .iter()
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
        return Err(invalid(
            "Manager repair planning document is missing or ambiguous",
        ));
    }
    let metadata = matches[0]
        .metadata
        .as_ref()
        .ok_or_else(|| invalid("Manager repair planning metadata is missing"))?;
    let root_uid = metadata
        .task_intent_uid
        .as_deref()
        .ok_or_else(|| invalid("Manager repair TaskIntent owner is missing"))?;
    let roots = work
        .iter()
        .filter(|root| {
            root.uid == root_uid
                && root.parent_uid.is_none()
                && root.kind.starts_task_intent()
                && root.task_intent_root_uid() == Some(root_uid)
        })
        .collect::<Vec<_>>();
    if roots.len() != 1 || roots[0].feature_uid.as_deref() != Some(task.feature_uid.as_str()) {
        return Err(invalid("Manager repair TaskIntent owner is stale"));
    }
    super::super::evidence::validate_planning_document(
        store,
        work,
        planning_item_uid,
        task,
        root_uid,
    )?;
    Ok(root_uid.to_owned())
}

pub(in crate::core::lifecycle::store::corrective_plan_adoption::failed_checklist) fn finding_evidence_id(
    store: &PlanningStore,
    summary: &implementation::ManagerCodeReviewFindings,
    finding: &crate::harness::prompt_catalog::ReviewFindingV1,
) -> String {
    let identity = format!(
        "{}\0{}\0{}\0{}",
        store.project_id.hyphenated(),
        summary.task_uid,
        summary.subject_hash,
        finding.id
    );
    let digest = format!("{:x}", sha2::Sha256::digest(identity.as_bytes()));
    format!("code-review-finding:{}", &digest[..24])
}

fn invalid(message: &str) -> StoreError {
    StoreError::MalformedState(message.to_owned())
}
