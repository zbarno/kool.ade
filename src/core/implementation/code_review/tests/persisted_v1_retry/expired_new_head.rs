use super::*;

struct ExpiringReviewer {
    calls: AtomicUsize,
    identity: ReviewExecutionIdentity,
}

impl AiHarness for ExpiringReviewer {
    fn label(&self) -> String {
        "expiring reviewer fixture".into()
    }

    fn check_available(&self) -> Result<String, crate::error::AppError> {
        Ok("fixture".into())
    }

    fn execute(
        &self,
        _request: &crate::harness::PlanningRequest,
    ) -> Result<crate::harness::HarnessOutcome, crate::error::AppError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(crate::error::AppError::ProviderCapabilityEvidenceExpired {
            binding: Box::new(crate::harness::CapabilityRefreshBindingV1 {
                provider_id: "pi".into(),
                role: crate::execution::contract::HarnessRole::CodeReviewer,
                work_category: crate::persistence::harness_settings::QA.into(),
                selected_model: "review-model".into(),
                requested_model: Some("review-model".into()),
                observed_at_unix_ms: 1,
            }),
            proof: Box::new(crate::harness::CapabilityRefreshProofV1 {
                cli_version: "1.0.0".into(),
                authentication_mode: crate::execution::contract::AuthenticationModeV1::Environment,
                profile_evidence_id: "review-profile".into(),
            }),
        })
    }

    fn current_execution_identity(&self) -> Option<ReviewExecutionIdentity> {
        Some(self.identity.clone())
    }
}

/// Production boundary: dispatch a reviewer request after a new verified head
/// while an older failed receipt remains. The expiry must remain typed so the
/// lifecycle wrapper skips persisting the stale receipt. A unit check of the
/// receipt validator cannot prove this ordering. Uses a temporary local Git
/// repository and synthetic harness; no provider, Docker, or network. Setup:
/// three local commits and one saved receipt.
#[test]
fn expired_review_on_new_verified_head_propagates_before_old_receipt_persistence() {
    let root = tempfile::tempdir().unwrap();
    let task_repo = root.path().join("task-repo");
    std::fs::create_dir(&task_repo).unwrap();
    git(&task_repo, &["init", "--quiet", "--initial-branch=main"]);
    std::fs::write(task_repo.join("value.txt"), "base\n").unwrap();
    commit(&task_repo, "base");
    let base_sha = git(&task_repo, &["rev-parse", "HEAD"]);
    std::fs::write(task_repo.join("value.txt"), "first repair\n").unwrap();
    commit(&task_repo, "first repair");
    let old_head = git(&task_repo, &["rev-parse", "HEAD"]);

    let task_uid = "00000000-0000-4000-8000-000000000002";
    let ticket_text =
        "# Task\n\nFeature: F1\n\n## Acceptance criteria\n\n- File contains updated.\n";
    let approved_specification = "- File contains updated.\n";
    let mut state: Implementation = serde_json::from_value(serde_json::json!({
        "ticket": "task-ticket",
        "task_uid": task_uid,
        "ticket_text": ticket_text,
        "approved_specification": approved_specification,
        "branch": "task-branch",
        "base": "main",
        "base_commit": base_sha,
        "task_repository": task_repo,
        "task_repository_kind": "clone",
        "status": "verifying",
        "detail": "verification complete",
        "pr_url": null,
        "verified_head": old_head
    }))
    .unwrap();
    state.approved_specification = Some(approved_specification.into());

    let dir = root.path().join("implementation-state");
    std::fs::create_dir(&dir).unwrap();
    let report = "validated test receipt\n";
    std::fs::write(dir.join("verified-report.json"), report).unwrap();
    let (author, prior_receipt) = failed_v1_receipt(&state, &dir, report);
    let receipt_path = dir.join(RECEIPT_FILE);
    let prior_bytes = serde_json::to_vec(&prior_receipt).unwrap();
    crate::artifacts::atomic_write_bytes(&receipt_path, &prior_bytes).unwrap();

    std::fs::write(task_repo.join("value.txt"), "verified repair\n").unwrap();
    commit(&task_repo, "verified repair");
    state.verified_head = Some(git(&task_repo, &["rev-parse", "HEAD"]));

    let (progress, _progress_rx) = mpsc::channel();
    let runner = Runner {
        gh: "git".into(),
        runtime_config_source: None,
        deadline: Instant::now() + Duration::from_secs(30),
        cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        progress,
        authorization_verifier: None,
    };
    let harness = ExpiringReviewer {
        calls: AtomicUsize::new(0),
        identity: author,
    };

    let error = review_verified(None, &dir, &state, None, &harness, &runner, None).unwrap_err();
    assert!(is_provider_capability_expiry(&error));
    assert_eq!(harness.calls.load(Ordering::SeqCst), 1);
    assert_eq!(std::fs::read(&receipt_path).unwrap(), prior_bytes);
}
