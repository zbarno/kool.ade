use super::*;
mod corrective;
#[cfg(test)]
use corrective::corrective_review_subject_is_fresh;
use corrective::{FreshCorrectiveReviewContext, fresh_corrective_review_is_authorized};
use std::collections::HashSet;

pub(super) struct CachedReviewInput<'a> {
    pub(super) prior: Option<&'a super::super::CodeReviewReceiptV1>,
    pub(super) dir: &'a Path,
    pub(super) subject_hash: &'a str,
    pub(super) diff_hash: &'a str,
    pub(super) feature_uid: &'a str,
    pub(super) base_sha: &'a str,
    pub(super) head_sha: &'a str,
    pub(super) author: &'a ReviewExecutionIdentity,
    pub(super) lifecycle_task: Option<&'a crate::core::lifecycle::TaskRecord>,
    pub(super) requirements: &'a [String],
    pub(super) paths: &'a [String],
    pub(super) evidence_ids: &'a HashSet<String>,
    pub(super) review_evidence_sha256: &'a str,
    pub(super) retry_evidence_ids: &'a [&'a str],
    pub(super) checklist_requirement_ids: Option<&'a [String]>,
    pub(super) diff_text: &'a str,
    pub(super) report_summary: &'a str,
    pub(super) application_commands: &'a [String],
    pub(super) checklist_bindings: &'a [super::checklist_binding::NewTestBinding],
    pub(super) has_application_verification: bool,
    pub(super) authorized_arbitration: bool,
}

pub(super) fn reuse_or_require_resolution(
    input: CachedReviewInput<'_>,
) -> anyhow::Result<Option<VerifiedReviewOutcome>> {
    let CachedReviewInput {
        prior,
        dir,
        subject_hash,
        diff_hash,
        feature_uid,
        base_sha,
        head_sha,
        author,
        lifecycle_task,
        requirements,
        paths,
        evidence_ids,
        review_evidence_sha256,
        retry_evidence_ids,
        checklist_requirement_ids,
        diff_text,
        report_summary,
        application_commands,
        checklist_bindings,
        has_application_verification,
        authorized_arbitration,
    } = input;
    let Some(receipt) = prior else {
        return Ok(None);
    };
    let legacy_checklist = has_legacy_checklist(receipt);
    if legacy_checklist {
        let complete_current_matrix = checklist_requirement_ids.is_some_and(|ids| !ids.is_empty());
        let retry_prior_matches =
            super::super::recovery::retry_prior_receipt_matches(dir, receipt)?;
        anyhow::ensure!(
            legacy_checklist_retry_is_authorized(LegacyChecklistRetryContext {
                receipt,
                complete_current_matrix,
                authorized_arbitration,
                retry_prior_matches,
                head_sha,
                diff_hash,
                subject_hash,
                review_evidence_sha256,
                has_application_verification: evidence_ids
                    .contains("application-verification-results-v1"),
            }) || fresh_corrective_review_is_authorized(FreshCorrectiveReviewContext {
                receipt,
                lifecycle_task,
                feature_uid,
                base_sha,
                head_sha,
                diff_hash,
                subject_hash,
                requirements,
                checklist_requirement_ids,
                evidence_ids,
                has_application_verification,
            }),
            "legacy checklist receipt cannot be reused or upgraded without an authorized retry or a fresh adopted corrective-plan review with the current complete checklist"
        );
    }
    if receipt.subject_hash == subject_hash
        && receipt.diff_hash == diff_hash
        && receipt.feature_uid == feature_uid
        && receipt.base_sha == base_sha
        && receipt.head_sha == head_sha
        && receipt.author_run_id == author.execution_id
        && receipt.author_session_id == author.session_id
        && receipt.requirements == requirements
        && receipt.affected_paths == paths
        && super::super::receipt::has_exact_evidence_set(&receipt.evidence_ids, evidence_ids)
        && receipt.review_evidence_sha256 == review_evidence_sha256
        && super::super::receipt::uses_current_prompt(receipt)
        && super::super::receipt::is_approved_verdict(&receipt.verdict)
    {
        super::super::verdict::validate_checklist_coverage(
            &receipt.verdict,
            evidence_ids,
            super::super::verdict::ChecklistValidationContext {
                checklist_requirement_ids,
                has_application_verification,
                paths,
                diff_text,
                report_summary,
                application_commands,
                checklist_bindings,
            },
        )?;
        let proof = super::outcome::validated_review_proof(dir, receipt)?;
        return Ok(Some(VerifiedReviewOutcome {
            proof,
            verdict: Ok(()),
        }));
    }
    if super::super::receipt::same_code_failed_review_requires_manager_resolution(
        receipt,
        super::super::receipt::ReviewRetryEvidence {
            base_sha,
            head_sha,
            diff_hash,
            subject_hash,
            evidence_sha256: review_evidence_sha256,
            evidence_ids: retry_evidence_ids,
            authorized_arbitration,
        },
    ) {
        let pending_negative_gate = lifecycle_task
            .is_some_and(|task| super::super::has_recorded_failed_review_gate(task, receipt));
        if receipt.subject_hash == subject_hash
            && receipt.diff_hash == diff_hash
            && receipt.feature_uid == feature_uid
            && receipt.base_sha == base_sha
            && receipt.head_sha == head_sha
            && receipt.author_run_id == author.execution_id
            && receipt.author_session_id == author.session_id
            && receipt.requirements == requirements
            && receipt.affected_paths == paths
            && super::super::receipt::has_exact_evidence_set(&receipt.evidence_ids, evidence_ids)
            && receipt.review_evidence_sha256 == review_evidence_sha256
            && super::super::receipt::uses_current_prompt(receipt)
        {
            anyhow::ensure!(
                pending_negative_gate,
                "Independent code review did not pass; Manager resolution is required before retry. Findings are persisted in {}",
                dir.join(super::super::RECEIPT_FILE).display()
            );
            super::super::verdict::validate_checklist_coverage(
                &receipt.verdict,
                evidence_ids,
                super::super::verdict::ChecklistValidationContext {
                    checklist_requirement_ids,
                    has_application_verification,
                    paths,
                    diff_text,
                    report_summary,
                    application_commands,
                    checklist_bindings,
                },
            )?;
            let proof = super::outcome::validated_review_proof(dir, receipt)?;
            return Ok(Some(VerifiedReviewOutcome {
                proof,
                verdict: Err(anyhow::anyhow!(
                    "Independent code review did not pass; Manager resolution is required before retry. Findings are persisted in {}",
                    dir.join(super::super::RECEIPT_FILE).display()
                )),
            }));
        }
        anyhow::bail!(
            "Independent code review did not pass; Manager resolution is required before retry. Findings are persisted in {}",
            dir.join(super::super::RECEIPT_FILE).display()
        );
    }
    Ok(None)
}

fn is_pure_review_unable(receipt: &super::super::CodeReviewReceiptV1) -> bool {
    receipt.verdict.outcome == Some(crate::harness::prompt_catalog::ReviewOutcomeV1::ReviewUnable)
        && receipt.verdict.findings.is_empty()
}

fn has_legacy_checklist(receipt: &super::super::CodeReviewReceiptV1) -> bool {
    receipt
        .evidence_ids
        .iter()
        .any(|id| id == "validated-repair-checklist-v1")
        && !receipt
            .requirements
            .iter()
            .any(|id| is_canonical_direction_item_requirement(id))
}

fn is_canonical_direction_item_requirement(id: &str) -> bool {
    let Some(marker) = id.strip_prefix("direction_item=") else {
        return false;
    };
    let Some((decision_uid, item_number)) = marker.split_once('/') else {
        return false;
    };
    if item_number.contains('/') || !super::super::support::is_uuid(decision_uid) {
        return false;
    }
    item_number
        .parse::<u8>()
        .is_ok_and(|number| (1..=12).contains(&number) && number.to_string() == item_number)
}

struct LegacyChecklistRetryContext<'a> {
    receipt: &'a super::super::CodeReviewReceiptV1,
    complete_current_matrix: bool,
    authorized_arbitration: bool,
    retry_prior_matches: bool,
    head_sha: &'a str,
    diff_hash: &'a str,
    subject_hash: &'a str,
    review_evidence_sha256: &'a str,
    has_application_verification: bool,
}

fn legacy_checklist_retry_is_authorized(context: LegacyChecklistRetryContext<'_>) -> bool {
    let LegacyChecklistRetryContext {
        receipt,
        complete_current_matrix,
        authorized_arbitration,
        retry_prior_matches,
        head_sha,
        diff_hash,
        subject_hash,
        review_evidence_sha256,
        has_application_verification,
    } = context;
    let authorized_unable_retry = is_pure_review_unable(receipt)
        && retry_prior_matches
        && receipt.head_sha == head_sha
        && receipt.diff_hash == diff_hash
        && receipt.subject_hash != subject_hash
        && receipt.review_evidence_sha256 != review_evidence_sha256
        && has_application_verification;
    complete_current_matrix && (authorized_arbitration || authorized_unable_retry)
}

#[cfg(test)]
#[path = "cache/tests.rs"]
mod tests;
