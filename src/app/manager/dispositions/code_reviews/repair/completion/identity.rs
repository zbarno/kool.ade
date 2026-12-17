use crate::core::implementation::{ManagerCodeReviewFindings, ManagerRepairContextV1};

pub(super) fn repair_finding_identity_resolved(
    finding_id: &str,
    fingerprint: Option<&str>,
    review: &ManagerCodeReviewFindings,
) -> bool {
    review.pass
        && !review.findings.iter().any(|finding| {
            finding.id == finding_id
                || fingerprint
                    == Some(crate::core::implementation::finding_fingerprint(finding).as_str())
        })
}

pub(super) fn review_matches_new_head(
    context: &ManagerRepairContextV1,
    review_head: &str,
    review_subject: &str,
    current_head: Option<&str>,
    current_subject: Option<&str>,
) -> bool {
    current_head == Some(review_head)
        && current_subject == Some(review_subject)
        && review_head != context.reviewed_head_sha
        && review_subject != context.reviewed_subject_hash
}
