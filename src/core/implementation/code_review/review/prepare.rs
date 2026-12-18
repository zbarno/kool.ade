use super::*;
use std::collections::HashSet;

pub(super) struct ReviewPreparationInput<'a> {
    pub(super) dir: &'a Path,
    pub(super) state: &'a Implementation,
    pub(super) feature_uid: &'a str,
    pub(super) approved_plan_hash: &'a str,
    pub(super) subject_hash: &'a str,
    pub(super) diff_hash: &'a str,
    pub(super) head: &'a str,
    pub(super) diff_text: &'a str,
    pub(super) spec: &'a str,
    pub(super) report_summary: &'a str,
    pub(super) app_verification: Option<&'a str>,
    pub(super) repair_checklist: Option<&'a evidence::ValidatedRepairChecklist>,
    pub(super) checklist_test_bindings: Option<&'a str>,
    pub(super) approved_reference: Option<&'a str>,
    pub(super) review_policy_context: &'a str,
    pub(super) requirements: &'a [String],
    pub(super) paths: &'a [String],
    pub(super) application_commands: &'a [String],
    pub(super) checklist_bindings: &'a [super::checklist_binding::NewTestBinding],
    pub(super) subject_context: &'a str,
    pub(super) author: &'a ReviewExecutionIdentity,
    pub(super) lifecycle_task: Option<&'a crate::core::lifecycle::TaskRecord>,
    pub(super) prior_receipt: Option<&'a CodeReviewReceiptV1>,
    pub(super) retry_evidence_hash: &'a str,
    pub(super) arbitration: Option<&'a CodeReviewArbitrationContext>,
}

pub(super) struct PreparedReviewRequest {
    pub(super) request: PlanningRequest,
    pub(super) manifest: crate::harness::prompt_catalog::PromptManifest,
    pub(super) evidence_ids: HashSet<String>,
    pub(super) reviewer: ReviewExecutionIdentity,
}

pub(super) enum ReviewPreparation {
    Cached(Box<VerifiedReviewOutcome>),
    Request(Box<PreparedReviewRequest>),
}

pub(super) fn prepare_review(
    input: ReviewPreparationInput<'_>,
) -> anyhow::Result<ReviewPreparation> {
    let ReviewPreparationInput {
        dir,
        state,
        feature_uid,
        approved_plan_hash,
        subject_hash,
        diff_hash,
        head,
        diff_text,
        spec,
        report_summary,
        app_verification,
        repair_checklist,
        checklist_test_bindings,
        approved_reference,
        review_policy_context,
        requirements,
        paths,
        application_commands,
        checklist_bindings,
        subject_context,
        author,
        lifecycle_task,
        prior_receipt,
        retry_evidence_hash,
        arbitration,
    } = input;
    let reviewer = ReviewExecutionIdentity {
        execution_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        session_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        runtime_qa_screenshot_review: None,
    };
    ensure_identity(&reviewer, "reviewer")?;
    anyhow::ensure!(
        reviewer.execution_id != author.execution_id && reviewer.session_id != author.session_id,
        "Independent code review is blocked: reviewer identity is not independent"
    );
    let (request, manifest, evidence_ids) = build_request(CodeReviewRequestInput {
        target: state.into(),
        feature_uid,
        subject_hash,
        approved_plan_hash,
        diff: diff_text,
        spec,
        report: report_summary,
        app_verification,
        repair_checklist: repair_checklist.map(|checklist| checklist.text.as_str()),
        checklist_test_bindings,
        approved_reference,
        review_policy_context: Some(review_policy_context),
        requirements,
        subject_context,
        author,
        reviewer: &reviewer,
        arbitration,
    })?;
    let retry_evidence_ids = if app_verification.is_some() {
        vec!["application-verification-results-v1"]
    } else {
        Vec::new()
    };
    if let Some(outcome) = cache::reuse_or_require_resolution(cache::CachedReviewInput {
        prior: prior_receipt,
        dir,
        subject_hash,
        diff_hash,
        feature_uid,
        base_sha: &state.base_commit,
        head_sha: head,
        author,
        lifecycle_task,
        requirements,
        paths,
        evidence_ids: &evidence_ids,
        review_evidence_sha256: retry_evidence_hash,
        retry_evidence_ids: &retry_evidence_ids,
        checklist_requirement_ids: repair_checklist
            .map(|checklist| checklist.requirement_ids.as_slice()),
        diff_text,
        report_summary,
        application_commands,
        checklist_bindings,
        has_application_verification: app_verification.is_some(),
        authorized_arbitration: arbitration.is_some(),
    })? {
        return Ok(ReviewPreparation::Cached(Box::new(outcome)));
    }
    Ok(ReviewPreparation::Request(Box::new(
        PreparedReviewRequest {
            request,
            manifest,
            evidence_ids,
            reviewer,
        },
    )))
}
