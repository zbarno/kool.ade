use super::{Failure, FailureKind, Implementation, RecoveryDisposition};
use serde::{Deserialize, Serialize};
use std::path::Path;

const FILE: &str = "code-review-refresh-resume-v1.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CodeReviewRefreshResumeV1 {
    pub schema_version: u8,
    pub failure_kind: FailureKind,
    pub recovery: RecoveryDisposition,
    pub verified_head: String,
    pub binding: crate::harness::CapabilityRefreshBindingV1,
    pub proof: crate::harness::CapabilityRefreshProofV1,
}

pub(crate) fn is_review_failure(failure: &Failure) -> bool {
    failure.kind == FailureKind::ProviderCapabilityMismatch
        && failure.recovery == RecoveryDisposition::AwaitCapabilityRefresh
        && failure
            .capability_refresh_binding
            .as_ref()
            .is_some_and(|binding| {
                binding.is_valid()
                    && binding.role == crate::execution::contract::HarnessRole::CodeReviewer
                    && binding.work_category == crate::persistence::harness_settings::QA
            })
        && failure
            .capability_refresh_proof
            .as_ref()
            .is_some_and(crate::harness::CapabilityRefreshProofV1::is_valid)
}

pub(crate) fn save(dir: &Path, state: &Implementation, failure: &Failure) -> anyhow::Result<()> {
    anyhow::ensure!(
        is_review_failure(failure),
        "saved failure is not a valid automatic CodeReviewer capability refresh"
    );
    let verified_head = state
        .verified_head
        .as_deref()
        .filter(|head| !head.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("verified task head is missing"))?;
    let binding = failure
        .capability_refresh_binding
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("CodeReviewer route binding is missing"))?;
    let proof = failure
        .capability_refresh_proof
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("CodeReviewer refresh proof is missing"))?;
    let record = CodeReviewRefreshResumeV1 {
        schema_version: 1,
        failure_kind: failure.kind,
        recovery: failure.recovery,
        verified_head: verified_head.to_owned(),
        binding: binding.clone(),
        proof: proof.clone(),
    };
    crate::artifacts::atomic_write_bytes(&dir.join(FILE), &serde_json::to_vec(&record)?)?;
    Ok(())
}

pub(crate) fn load(dir: &Path, verified_head: &str) -> anyhow::Result<CodeReviewRefreshResumeV1> {
    let path = dir.join(FILE);
    let metadata = std::fs::symlink_metadata(&path)?;
    anyhow::ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink() && metadata.len() <= 4096,
        "CodeReviewer refresh resume record is missing or invalid"
    );
    let record: CodeReviewRefreshResumeV1 = serde_json::from_slice(&std::fs::read(path)?)?;
    anyhow::ensure!(
        record.schema_version == 1
            && record.failure_kind == FailureKind::ProviderCapabilityMismatch
            && record.recovery == RecoveryDisposition::AwaitCapabilityRefresh
            && record.verified_head == verified_head
            && record.binding.is_valid()
            && record.binding.role == crate::execution::contract::HarnessRole::CodeReviewer
            && record.binding.work_category == crate::persistence::harness_settings::QA
            && record.proof.is_valid(),
        "CodeReviewer refresh resume record does not match the current verified task or valid saved proof"
    );
    Ok(record)
}

pub(crate) fn load_for_state(
    dir: &Path,
    verified_head: Option<&str>,
) -> anyhow::Result<Option<CodeReviewRefreshResumeV1>> {
    let path = dir.join(FILE);
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
        Ok(_) => {
            let head = verified_head.ok_or_else(|| {
                anyhow::anyhow!("CodeReviewer refresh record has no verified task head")
            })?;
            load(dir, head).map(Some)
        }
    }
}

pub(crate) fn clear(dir: &Path) -> anyhow::Result<()> {
    match std::fs::remove_file(dir.join(FILE)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure() -> Failure {
        Failure::awaiting_capability_refresh_with_proof(
            "expired reviewer proof",
            crate::harness::CapabilityRefreshBindingV1 {
                provider_id: "pi".into(),
                role: crate::execution::contract::HarnessRole::CodeReviewer,
                work_category: crate::persistence::harness_settings::QA.into(),
                selected_model: "selected-model".into(),
                requested_model: Some("selected-model".into()),
                observed_at_unix_ms: 1,
            },
            crate::harness::CapabilityRefreshProofV1 {
                cli_version: "1.0.0".into(),
                authentication_mode: crate::execution::contract::AuthenticationModeV1::Environment,
                profile_evidence_id: "review-profile".into(),
            },
        )
    }

    #[test]
    fn typed_review_resume_requires_the_saved_automatic_failure_and_valid_proof() {
        let mut saved = failure();
        assert!(is_review_failure(&saved));
        saved.capability_refresh_proof = None;
        assert!(!is_review_failure(&saved));
        let mut action_required = failure();
        action_required.recovery = RecoveryDisposition::UserAction;
        assert!(!is_review_failure(&action_required));
    }
}
