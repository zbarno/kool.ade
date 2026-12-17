use super::*;
#[cfg(test)]
#[path = "batching/tests.rs"]
mod tests;

pub(super) fn mark_dispatch_attention(
    project: &mut Project,
    index: usize,
    detail: &str,
) -> Option<(String, String)> {
    let mut changed = project.planning_work[index].status != WorkStatus::NeedsAttention;
    project.planning_work[index].status = WorkStatus::NeedsAttention;
    let blocker = format!("Blocked: {detail}");
    if !project.planning_work[index].detail.contains(&blocker) {
        project.planning_work[index]
            .detail
            .push_str(&format!("\n\n{blocker}"));
        changed = true;
    }
    if changed && let Err(error) = project.save_planning_work() {
        project.activity.pending.push(format!(
            "Code-review repair requires attention, but its disposition status could not be saved: {error}"
        ));
    }
    None
}

pub(super) fn task_review_matches_repair(
    task: &crate::core::lifecycle::TaskRecord,
    disposition: &crate::core::planning_work::CodeReviewFindingDispositionV1,
    verified_head: &str,
) -> bool {
    task.phase == crate::core::lifecycle::TaskPhase::Repairing
        && task.reviewed_code_head_sha.as_deref() == Some(verified_head)
        && task.reviewed_code_subject_sha256.as_deref() == Some(disposition.subject_hash.as_str())
}

pub(super) fn consolidated_repair_authorized(
    task: &crate::core::lifecycle::TaskRecord,
    subject_hash: &str,
    verified_head: &str,
) -> bool {
    task.phase == crate::core::lifecycle::TaskPhase::Repairing
        && task.repair_attempts == 3
        && task.repair_budget_exhausted()
        && task
            .consolidated_repair
            .as_ref()
            .is_some_and(|authorization| {
                !authorization.consumed
                    && authorization.task_uid == task.task_uid
                    && authorization.approved_plan_sha256 == task.approved_plan_sha256
                    && authorization.review_subject_sha256 == subject_hash
                    && authorization.review_diff_sha256
                        == task.implementation_sha256.clone().unwrap_or_default()
                    && authorization.reviewed_head_sha == verified_head
                    && task.reviewed_code_subject_sha256.as_deref() == Some(subject_hash)
                    && task.reviewed_code_head_sha.as_deref() == Some(verified_head)
                    && task.code_review.as_ref().is_some_and(|review| {
                        review.receipt_uid == authorization.review_receipt_uid
                            && review.subject_sha256 == authorization.review_diff_sha256
                            && review.actor
                                == crate::core::lifecycle::GateActor::IndependentReviewer
                            && review.decision
                                == crate::core::lifecycle::GateDecision::ChangesRequested
                    })
            })
}

pub(super) fn is_current_assignment_candidate(
    work: &Work,
    phase: crate::core::lifecycle::TaskPhase,
    reviewed_head: Option<&str>,
    reviewed_subject: Option<&str>,
    state_head: Option<&str>,
) -> bool {
    work.kind == WorkKind::CodeReviewDisposition
        && matches!(
            work.status,
            WorkStatus::Todo | WorkStatus::Done | WorkStatus::NeedsAttention
        )
        && work
            .code_review_disposition
            .as_ref()
            .is_some_and(|disposition| {
                disposition.status == CodeReviewDispositionStatusV1::AssignedRepair
                    && phase == crate::core::lifecycle::TaskPhase::Repairing
                    && reviewed_head == state_head
                    && reviewed_subject == Some(disposition.subject_hash.as_str())
            })
}

pub(super) fn receipt_matches_repair(
    task: &crate::core::lifecycle::TaskRecord,
    summary: &implementation::ManagerCodeReviewFindings,
    disposition: &crate::core::planning_work::CodeReviewFindingDispositionV1,
    verified_head: &str,
) -> bool {
    !summary.pass
        && summary.subject_hash == disposition.subject_hash
        && summary.head_sha == verified_head
        && task.planning_item_uid.as_deref() == Some(summary.task_uid.as_str())
        && task.implementation_sha256.as_deref() == Some(summary.diff_hash.as_str())
        && task.code_review.as_ref().is_some_and(|review| {
            review.subject_sha256 == summary.diff_hash
                && review.subject_uid == task.task_uid
                && review.decision == crate::core::lifecycle::GateDecision::ChangesRequested
                && review.reviewer_run_id.as_deref() == Some(summary.reviewer_run_id.as_str())
                && review.reviewer_session_id.as_deref()
                    == Some(summary.reviewer_session_id.as_str())
                && review.author_run_id.as_deref() == Some(summary.author_run_id.as_str())
                && review.author_session_id.as_deref() == Some(summary.author_session_id.as_str())
                && review.actor == crate::core::lifecycle::GateActor::IndependentReviewer
        })
}

pub(super) fn compatible_siblings(
    project: &Project,
    primary_index: usize,
    task_uid: &str,
    subject_hash: &str,
    summary: &implementation::ManagerCodeReviewFindings,
    allow_needs_attention: bool,
    current: &[(
        crate::harness::prompt_catalog::EvidenceItem,
        crate::app::manager::catalog::code_reviews::FindingTarget,
    )],
) -> Result<
    (
        Vec<implementation::ManagerCodeReviewRepairFindingV1>,
        Vec<usize>,
    ),
    String,
> {
    let mut siblings = Vec::new();
    let mut indices = Vec::new();
    let expected_receipt = crate::app::manager::catalog::code_reviews::receipt_binding(summary);
    let mut seen_ids = std::collections::HashSet::new();
    let mut seen_fingerprints = std::collections::HashSet::new();
    let primary = project.planning_work[primary_index]
        .code_review_disposition
        .as_ref()
        .ok_or_else(|| "primary repair disposition disappeared".to_owned())?;
    match primary.receipt_binding.as_deref() {
        Some(binding) if binding != expected_receipt => {
            return Err("primary disposition is bound to a different review receipt".into());
        }
        None | Some(_) => {}
    };
    seen_ids.insert(primary.finding_id.clone());
    if let Some(fingerprint) = primary.finding_fingerprint.as_ref() {
        seen_fingerprints.insert(fingerprint.clone());
    }
    let mut receipt_ids = std::collections::HashSet::new();
    let mut receipt_fingerprints = std::collections::HashSet::new();
    for finding in summary
        .findings
        .iter()
        .filter(|finding| finding.scope == Some(FindingScopeV1::Blocking))
    {
        if !receipt_ids.insert(finding.id.as_str())
            || !receipt_fingerprints.insert(implementation::finding_fingerprint(finding))
        {
            return Err("validated receipt contains duplicate blocking finding identities".into());
        }
    }
    for finding in summary
        .findings
        .iter()
        .filter(|finding| finding.scope == Some(FindingScopeV1::Blocking))
    {
        let fingerprint = implementation::finding_fingerprint(finding);
        if !current.iter().any(|(evidence, target)| {
            target.task_uid == task_uid
                && target.subject_hash == subject_hash
                && target.finding_id == finding.id
                && target.finding_fingerprint == fingerprint
                && target.scope == FindingScopeV1::Blocking
                && target.receipt_binding == expected_receipt
                && !evidence.id.is_empty()
        }) {
            return Err(format!(
                "current blocking finding {} has no validated evidence target",
                finding.id
            ));
        }
    }
    for (evidence, target) in current.iter().filter(|(_, target)| {
        target.task_uid == task_uid
            && target.subject_hash == subject_hash
            && target.scope == FindingScopeV1::Blocking
    }) {
        let has_disposition = project.planning_work.iter().any(|work| {
            work.kind == WorkKind::CodeReviewDisposition
                && work.parent_uid.as_deref() == Some(task_uid)
                && work
                    .code_review_disposition
                    .as_ref()
                    .is_some_and(|disposition| {
                        disposition.subject_hash == subject_hash
                            && disposition.finding_id == target.finding_id
                            && disposition.finding_fingerprint.as_deref()
                                == Some(target.finding_fingerprint.as_str())
                            && disposition.evidence_ref == evidence.id
                    })
        });
        if !has_disposition {
            return Err(format!(
                "current blocking finding {} has no Manager disposition",
                target.finding_id
            ));
        }
    }
    for (index, candidate) in project.planning_work.iter().enumerate() {
        if index == primary_index
            || candidate.kind != WorkKind::CodeReviewDisposition
            || candidate.parent_uid.as_deref() != Some(task_uid)
        {
            continue;
        }
        let Some(disposition) = candidate.code_review_disposition.as_ref() else {
            continue;
        };
        if disposition.status != CodeReviewDispositionStatusV1::AssignedRepair {
            continue;
        }
        if disposition.subject_hash != subject_hash {
            if matches!(
                candidate.status,
                WorkStatus::Done | WorkStatus::NeedsAttention
            ) {
                continue;
            }
            return Err(format!(
                "assigned sibling {} is stale for the current review subject",
                disposition.finding_id
            ));
        }
        if !(matches!(candidate.status, WorkStatus::Todo | WorkStatus::Done)
            || allow_needs_attention && candidate.status == WorkStatus::NeedsAttention)
            || disposition
                .receipt_binding
                .as_deref()
                .is_some_and(|binding| binding != expected_receipt)
        {
            return Err(format!(
                "assigned sibling {} is stale or already in progress",
                disposition.finding_id
            ));
        }
        if !seen_ids.insert(disposition.finding_id.clone())
            || disposition
                .finding_fingerprint
                .as_ref()
                .is_none_or(|value| !seen_fingerprints.insert(value.clone()))
        {
            return Err("duplicate assigned finding identity in the same review batch".into());
        }
        let Some((evidence, _)) = current.iter().find(|(evidence, target)| {
            evidence.id == disposition.evidence_ref
                && target.task_uid == task_uid
                && target.subject_hash == subject_hash
                && target.finding_id == disposition.finding_id
                && target.finding_fingerprint
                    == disposition
                        .finding_fingerprint
                        .as_deref()
                        .unwrap_or_default()
                && target.scope == FindingScopeV1::Blocking
                && target.receipt_binding == expected_receipt
        }) else {
            return Err(format!(
                "assigned sibling {} is stale, missing, or bound to a different receipt",
                disposition.finding_id
            ));
        };
        if !summary.findings.iter().any(|finding| {
            finding.id == disposition.finding_id
                && Some(implementation::finding_fingerprint(finding).as_str())
                    == disposition.finding_fingerprint.as_deref()
                && finding.scope == Some(FindingScopeV1::Blocking)
        }) {
            return Err(format!(
                "assigned sibling {} is absent from the validated receipt",
                disposition.finding_id
            ));
        }
        siblings.push(implementation::ManagerCodeReviewRepairFindingV1 {
            work_id: candidate.uid.clone(),
            finding_id: disposition.finding_id.clone(),
            finding_fingerprint: disposition.finding_fingerprint.clone().unwrap_or_default(),
            evidence_ref: evidence.id.clone(),
            manager_reason: disposition.decision_reason.clone(),
            finding_record: evidence.content.clone(),
        });
        indices.push(index);
    }
    Ok((siblings, indices))
}
