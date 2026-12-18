#[derive(Debug)]
pub(super) enum LifecycleReviewResult {
    Expired(anyhow::Error),
    Verdict(anyhow::Result<()>),
}

pub(super) fn persist_lifecycle_review_result(
    result: anyhow::Result<super::super::code_review::VerifiedReviewOutcome>,
    persist: impl FnOnce(&super::super::code_review::VerifiedReviewProof) -> anyhow::Result<()>,
) -> anyhow::Result<LifecycleReviewResult> {
    match result {
        Err(error) if super::super::code_review::is_provider_capability_expiry(&error) => {
            Ok(LifecycleReviewResult::Expired(error))
        }
        Err(error) => Ok(LifecycleReviewResult::Verdict(Err(error))),
        Ok(outcome) => {
            persist(&outcome.proof)?;
            Ok(LifecycleReviewResult::Verdict(outcome.verdict))
        }
    }
}
