#[derive(Debug)]
pub(super) enum LifecycleReviewResult {
    Expired(anyhow::Error),
    Verdict(anyhow::Result<()>),
}

pub(super) fn persist_lifecycle_review_result(
    result: anyhow::Result<()>,
    persist: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<LifecycleReviewResult> {
    match result {
        Err(error) if super::super::code_review::is_provider_capability_expiry(&error) => {
            Ok(LifecycleReviewResult::Expired(error))
        }
        verdict => {
            persist()?;
            Ok(LifecycleReviewResult::Verdict(verdict))
        }
    }
}
