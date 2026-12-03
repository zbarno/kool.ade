use super::PullRequestPreparationStatus as PrStatus;
use crate::core::implementation::ImplementationStatus;

pub fn pull_request_publication_action_enabled(
    lifecycle_status: Option<PrStatus>,
    implementation_status: ImplementationStatus,
    has_pull_request_url: bool,
) -> bool {
    match lifecycle_status {
        Some(PrStatus::AwaitingAuthorization) => {
            matches!(
                implementation_status,
                ImplementationStatus::ReadyToPublish | ImplementationStatus::AwaitingApproval
            ) && !has_pull_request_url
        }
        Some(PrStatus::NeedsAttention) => {
            implementation_status == ImplementationStatus::Completed && !has_pull_request_url
        }
        _ => false,
    }
}

pub fn pull_request_gate_refresh_action_enabled(
    task_phase: Option<super::TaskPhase>,
    implementation_status: ImplementationStatus,
    has_pull_request_url: bool,
) -> bool {
    task_phase == Some(super::TaskPhase::ReReview)
        && implementation_status == ImplementationStatus::AwaitingApproval
        && !has_pull_request_url
}

impl super::GateReceipt {
    /// Only the explicit controller-side Create PR action issues this receipt.
    pub(crate) fn approve_pull_request(
        work_item_uid: &str,
        subject_sha256: &str,
        recorded_at_unix_ms: u64,
    ) -> Self {
        Self {
            receipt_uid: uuid::Uuid::new_v4().hyphenated().to_string(),
            subject_uid: work_item_uid.to_owned(),
            subject_sha256: subject_sha256.to_owned(),
            actor: super::GateActor::User,
            decision: super::GateDecision::Approved,
            recorded_at_unix_ms,
            evidence_refs: vec![format!("user-action:create-pr:{work_item_uid}")],
            prompt_sha256: None,
            prompt_manifest: None,
            reviewer_run_id: None,
            author_run_id: None,
            reviewer_session_id: None,
            author_session_id: None,
        }
    }

    pub(crate) fn approves_pull_request(
        &self,
        work_item_uid: &str,
        subject_sha256: Option<&str>,
    ) -> bool {
        self.validate().is_ok()
            && self.actor == super::GateActor::User
            && self.decision == super::GateDecision::Approved
            && self.subject_uid == work_item_uid
            && Some(self.subject_sha256.as_str()) == subject_sha256
            && self.evidence_refs == [format!("user-action:create-pr:{work_item_uid}")]
    }
}

#[cfg(test)]
mod tests {
    use super::pull_request_publication_action_enabled as enabled;
    use crate::core::{
        implementation::ImplementationStatus as Implementation,
        lifecycle::PullRequestPreparationStatus as Pr,
    };

    #[test]
    fn initial_publication_requires_reviewed_unpublished_implementation() {
        assert!(enabled(
            Some(Pr::AwaitingAuthorization),
            Implementation::ReadyToPublish,
            false
        ));
        assert!(enabled(
            Some(Pr::AwaitingAuthorization),
            Implementation::AwaitingApproval,
            false
        ));
        assert!(!enabled(
            Some(Pr::AwaitingAuthorization),
            Implementation::Completed,
            false
        ));
        assert!(!enabled(
            Some(Pr::AwaitingAuthorization),
            Implementation::ReadyToPublish,
            true
        ));
    }

    #[test]
    fn retry_requires_completed_needs_attention_work_without_known_pr_url() {
        assert!(enabled(
            Some(Pr::NeedsAttention),
            Implementation::Completed,
            false
        ));
        assert!(!enabled(
            Some(Pr::NeedsAttention),
            Implementation::Completed,
            true
        ));
        assert!(!enabled(
            Some(Pr::NeedsAttention),
            Implementation::ReadyToPublish,
            false
        ));
        assert!(!enabled(Some(Pr::Opened), Implementation::Completed, false));
    }

    #[test]
    fn gate_refresh_requires_re_review_and_no_published_pr() {
        use super::pull_request_gate_refresh_action_enabled as refresh;
        use crate::core::lifecycle::TaskPhase;

        assert!(refresh(
            Some(TaskPhase::ReReview),
            Implementation::AwaitingApproval,
            false
        ));
        assert!(!refresh(
            Some(TaskPhase::Done),
            Implementation::AwaitingApproval,
            false
        ));
        assert!(!refresh(
            Some(TaskPhase::ReReview),
            Implementation::Completed,
            false
        ));
        assert!(!refresh(
            Some(TaskPhase::ReReview),
            Implementation::AwaitingApproval,
            true
        ));
    }
}
