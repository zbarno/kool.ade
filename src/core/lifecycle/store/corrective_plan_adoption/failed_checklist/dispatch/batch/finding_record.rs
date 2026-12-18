use crate::core::implementation::ManagerCodeReviewFindings;

pub(super) fn finding_record(
    summary: &ManagerCodeReviewFindings,
    finding: &crate::harness::prompt_catalog::ReviewFindingV1,
) -> String {
    let content = format!(
        "task_uid={} subject_sha256={} diff_sha256={} head_sha={} finding_id={} requirement={} affected_requirements={:?} severity={:?} scope={:?} kind={:?} suggested_action={:?} rationale={} location={} repro={} correction={} reviewer_evidence_refs={}",
        summary.task_uid,
        summary.subject_hash,
        summary.diff_hash,
        summary.head_sha,
        finding.id,
        finding.requirement,
        finding.affected_requirement_ids,
        finding.severity,
        finding.scope,
        finding.kind,
        finding.suggested_action,
        crate::core::context_build::clip(&finding.rationale, 1024),
        crate::core::context_build::clip(&finding.location, 512),
        crate::core::context_build::clip(finding.repro.as_deref().unwrap_or("not provided"), 1024),
        crate::core::context_build::clip(&finding.proposed_correction, 1024),
        finding
            .evidence
            .iter()
            .take(16)
            .cloned()
            .collect::<Vec<_>>()
            .join(",")
    );
    crate::core::context_build::clip(&content, 4096)
}
