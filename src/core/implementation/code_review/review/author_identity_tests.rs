use super::*;

struct IdentityHarness(ReviewExecutionIdentity);

impl AiHarness for IdentityHarness {
    fn label(&self) -> String {
        "synthetic reviewer".into()
    }

    fn check_available(&self) -> Result<String, crate::error::AppError> {
        Ok("synthetic".into())
    }

    fn execute(
        &self,
        _request: &PlanningRequest,
    ) -> Result<crate::harness::HarnessOutcome, crate::error::AppError> {
        unreachable!("identity recovery does not dispatch a provider")
    }

    fn current_execution_identity(&self) -> Option<ReviewExecutionIdentity> {
        Some(self.0.clone())
    }
}

fn identity(seed: u128) -> ReviewExecutionIdentity {
    ReviewExecutionIdentity {
        execution_id: uuid::Uuid::from_u128(seed).hyphenated().to_string(),
        session_id: uuid::Uuid::from_u128(seed + 1).hyphenated().to_string(),
        runtime_qa_screenshot_review: None,
    }
}

fn save_refresh_record(root: &std::path::Path, head: &str) {
    crate::artifacts::atomic_write_bytes(
        &root.join("code-review-refresh-resume-v1.json"),
        &serde_json::to_vec(&crate::core::implementation::CodeReviewRefreshResumeV1 {
            schema_version: 1,
            failure_kind: crate::core::implementation::FailureKind::ProviderCapabilityMismatch,
            recovery: crate::core::implementation::RecoveryDisposition::AwaitCapabilityRefresh,
            verified_head: head.into(),
            binding: crate::harness::CapabilityRefreshBindingV1 {
                provider_id: "pi".into(),
                role: crate::execution::contract::HarnessRole::CodeReviewer,
                work_category: crate::persistence::harness_settings::QA.into(),
                selected_model: "selected-model".into(),
                requested_model: Some("selected-model".into()),
                observed_at_unix_ms: 1,
            },
            proof: crate::harness::CapabilityRefreshProofV1 {
                cli_version: "1.0.0".into(),
                authentication_mode: crate::execution::contract::AuthenticationModeV1::Environment,
                profile_evidence_id: "profile-id".into(),
            },
        })
        .unwrap(),
    )
    .unwrap();
}

#[test]
fn review_retry_uses_author_bound_to_the_same_verified_head() {
    let root = tempfile::tempdir().unwrap();
    save_refresh_record(root.path(), &"a".repeat(40));
    let report = b"saved verification receipt";
    std::fs::write(root.path().join("verified-report.json"), report).unwrap();
    let author = identity(1);
    let harness = IdentityHarness(identity(10));
    let path = root.path().join("verified-author-identity-v1.json");
    crate::artifacts::atomic_write_bytes(
        &path,
        &serde_json::to_vec(&VerifiedAuthorIdentityV1 {
            schema_version: 1,
            verified_head: "a".repeat(40),
            verified_report_sha256: digest(report),
            execution_id: author.execution_id.clone(),
            session_id: author.session_id.clone(),
        })
        .unwrap(),
    )
    .unwrap();

    let recovered = resolve_review_author(root.path(), &"a".repeat(40), &harness, None).unwrap();
    assert_eq!(recovered.execution_id, author.execution_id);
    assert_eq!(recovered.session_id, author.session_id);
}

#[test]
fn review_retry_rejects_stale_or_missing_author_instead_of_using_new_controller() {
    let root = tempfile::tempdir().unwrap();
    save_refresh_record(root.path(), &"a".repeat(40));
    let report = b"saved verification receipt";
    std::fs::write(root.path().join("verified-report.json"), report).unwrap();
    let harness = IdentityHarness(identity(10));
    let path = root.path().join("verified-author-identity-v1.json");
    crate::artifacts::atomic_write_bytes(
        &path,
        &serde_json::to_vec(&VerifiedAuthorIdentityV1 {
            schema_version: 1,
            verified_head: "b".repeat(40),
            verified_report_sha256: digest(report),
            execution_id: identity(1).execution_id,
            session_id: identity(1).session_id,
        })
        .unwrap(),
    )
    .unwrap();
    assert!(resolve_review_author(root.path(), &"a".repeat(40), &harness, None).is_err());
    std::fs::remove_file(path).unwrap();
    assert!(resolve_review_author(root.path(), &"a".repeat(40), &harness, None).is_err());
}

#[test]
fn review_retry_rejects_a_changed_saved_verification_report() {
    let root = tempfile::tempdir().unwrap();
    let head = "a".repeat(40);
    save_refresh_record(root.path(), &head);
    let report = b"original verified report";
    std::fs::write(root.path().join("verified-report.json"), report).unwrap();
    let author = identity(1);
    crate::artifacts::atomic_write_bytes(
        &root.path().join("verified-author-identity-v1.json"),
        &serde_json::to_vec(&VerifiedAuthorIdentityV1 {
            schema_version: 1,
            verified_head: head.clone(),
            verified_report_sha256: digest(report),
            execution_id: author.execution_id.clone(),
            session_id: author.session_id.clone(),
        })
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        load_bound_verified_report(root.path(), &head, Some(&author)).unwrap(),
        String::from_utf8(report.to_vec()).unwrap()
    );
    std::fs::write(root.path().join("verified-report.json"), b"changed report").unwrap();

    assert!(load_bound_verified_report(root.path(), &head, Some(&author)).is_err());
    assert!(
        resolve_review_author(root.path(), &head, &IdentityHarness(identity(10)), None).is_err()
    );
}
