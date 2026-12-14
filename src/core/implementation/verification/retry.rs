use super::*;

/// Fail closed for provider failures that another call with the same request
/// cannot repair. In particular, capability evidence is immutable for a run.
pub(super) fn terminal_harness_failure(error: &crate::error::AppError) -> Option<Failure> {
    if let Some(failure) = dependency_review_failure(error) {
        return Some(failure);
    }
    if let crate::error::AppError::ProviderCapabilityEvidenceExpired { binding, proof } = error {
        return Some(Failure::awaiting_capability_refresh_with_proof(
            "The selected CLI proof expired before provider dispatch. Refreshing eligibility; the unchanged bound route may resume after newer fresh proof arrives.",
            binding.as_ref().clone(),
            proof.as_ref().clone(),
        ));
    }
    let failure = match error {
        crate::error::AppError::HarnessExecutionFailed { failure }
            if matches!(
                failure.category,
                crate::harness::HarnessFailureCategory::Authentication
                    | crate::harness::HarnessFailureCategory::UnsupportedProviderCapability
            ) =>
        {
            failure
        }
        crate::error::AppError::ProviderCapabilityMismatch { .. } => {
            return Some(Failure::new(
                FailureKind::ProviderCapabilityMismatch,
                RecoveryDisposition::UserAction,
                format!(
                    "{}\nThe CLI eligibility refresh was requested. Resume implementation after the refreshed authentication and role-profile evidence is available.",
                    error.detail()
                ),
            ));
        }
        _ => return None,
    };
    let kind = if failure.category
        == crate::harness::HarnessFailureCategory::UnsupportedProviderCapability
    {
        FailureKind::ProviderCapabilityMismatch
    } else {
        FailureKind::Harness
    };
    Some(Failure::new(
        kind,
        RecoveryDisposition::UserAction,
        format!(
            "{}\nThis provider failure will not be retried with the same request. Resolve the authentication or capability issue, then Resume implementation.",
            error.detail()
        ),
    ))
}

const DEPENDENCY_REVIEW_PREFIX: &str =
    "Needs Attention: a specific dependency request needs review.";
const PREPARED_COMMAND_FAILURE_PREFIX: &str =
    "Needs Attention: offline command failed after preparation.";

fn dependency_review_failure(error: &crate::error::AppError) -> Option<Failure> {
    let crate::error::AppError::Other(detail) = error else {
        return None;
    };
    if let Some(detail) = detail.strip_prefix(PREPARED_COMMAND_FAILURE_PREFIX) {
        return Some(Failure::new(
            FailureKind::ExternalPrerequisite,
            RecoveryDisposition::UserAction,
            format!(
                "Offline command failed after preparation. {}\nInspect the command output and address build or capacity issues before Resume implementation.",
                detail.trim()
            ),
        ));
    }
    let detail = detail.strip_prefix(DEPENDENCY_REVIEW_PREFIX)?;
    Some(Failure::new(
        FailureKind::ExternalPrerequisite,
        RecoveryDisposition::UserAction,
        format!(
            "{}\nResolve the dependency request, then Resume implementation.",
            detail.trim()
        ),
    ))
}

#[cfg(test)]
#[path = "retry/tests.rs"]
mod tests;
