use super::*;
use crate::core::{
    implementation::publication::lifecycle::tests::fixture::Fixture,
    lifecycle::{LifecycleStore, PullRequestPreparationStatus, TaskPhase},
};
use sha2::{Digest as _, Sha256};
use std::{
    process::Command,
    sync::{Arc, atomic::AtomicBool, mpsc},
    time::{Duration, Instant},
};

#[test]
fn explicit_direction_requires_a_new_verified_candidate_before_review() {
    assert!(ensure_direction_candidate_changed("old-head", Some("new-head")).is_ok());
    assert!(ensure_direction_candidate_changed("old-head", Some("old-head")).is_err());
    assert!(ensure_direction_candidate_changed("old-head", None).is_err());
}

#[test]
fn exhausted_repair_rejects_invalid_authorization_before_author_dispatch_but_keeps_review_only_resume()
 {
    let dispatches = std::cell::Cell::new(0);
    assert!(exhausted_author_dispatch_blocked(true, false, false));
    if !exhausted_author_dispatch_blocked(true, false, false) {
        dispatches.set(dispatches.get() + 1);
    }
    assert_eq!(dispatches.get(), 0);
    assert!(!exhausted_author_dispatch_blocked(true, false, true));
    assert!(!exhausted_author_dispatch_blocked(true, true, false));
    assert!(!exhausted_author_dispatch_blocked(false, false, false));
}

#[test]
fn exhausted_running_task_allows_only_its_validated_qa_correction_author_dispatch() {
    assert!(author_correction_budget_blocked(true, false, false));
    assert!(!author_correction_budget_blocked(true, true, false));
    assert!(!author_correction_budget_blocked(true, false, true));
    assert!(!author_correction_budget_blocked(false, false, false));
}

#[test]
fn validated_qa_correction_selects_author_dispatch_before_review_retry() {
    let author_correction = author_correction_selected(false, false, true);
    assert!(author_correction);
    assert!(!review_retry_allowed(author_correction, false));
    assert!(!review_retry_allowed(false, true));
}

#[test]
fn qa_correction_holds_for_review_even_when_publication_is_configured() {
    assert_eq!(
        correction_publication_mode(true, PublicationMode::CreatePullRequest),
        PublicationMode::HoldForReview
    );
    assert_eq!(
        correction_publication_mode(false, PublicationMode::CreatePullRequest),
        PublicationMode::CreatePullRequest
    );
}

#[test]
fn lifecycle_review_wrapper_persists_only_fresh_validated_verdicts() {
    let expiry = anyhow::Error::new(crate::error::AppError::ProviderCapabilityEvidenceExpired {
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
    });
    let expiry_persisted = std::cell::Cell::new(false);
    let result = persist_lifecycle_review_result(Err(expiry), |_| {
        expiry_persisted.set(true);
        Ok(())
    })
    .unwrap();
    assert!(matches!(result, LifecycleReviewResult::Expired(_)));
    assert!(!expiry_persisted.get());

    let negative_outcome = |message: &str| super::super::code_review::VerifiedReviewOutcome {
        proof: super::super::code_review::VerifiedReviewProof {
            lifecycle_binding: None,
            receipt_sha256: "a".repeat(64),
            task_uid: "task".into(),
            subject_hash: "b".repeat(64),
            head_sha: "head".into(),
            diff_hash: "c".repeat(64),
            author_run_id: "author-run".into(),
            author_session_id: "author-session".into(),
        },
        verdict: Err(anyhow::anyhow!(message.to_owned())),
    };
    let changes_requested_persisted = std::cell::Cell::new(false);
    let result = persist_lifecycle_review_result(
        Ok(negative_outcome(
            "Independent code review found blocking issues; Manager resolution is required",
        )),
        |_| {
            changes_requested_persisted.set(true);
            Ok(())
        },
    )
    .unwrap();
    assert!(matches!(result, LifecycleReviewResult::Verdict(Err(_))));
    assert!(changes_requested_persisted.get());

    let review_unable_persisted = std::cell::Cell::new(false);
    let result = persist_lifecycle_review_result(
        Ok(negative_outcome(
            "Independent CodeReviewer reported review unable",
        )),
        |_| {
            review_unable_persisted.set(true);
            Ok(())
        },
    )
    .unwrap();
    assert!(matches!(result, LifecycleReviewResult::Verdict(Err(_))));
    assert!(review_unable_persisted.get());

    let stale_review_dir = tempfile::tempdir().unwrap();
    std::fs::write(
        stale_review_dir.path().join("code-review-v1.json"),
        br#"{"verdict":"approved","subject":"same-head-stale-cache"}"#,
    )
    .unwrap();
    let validation_error_persisted = std::cell::Cell::new(false);
    let result = persist_lifecycle_review_result(
        Err(anyhow::anyhow!("synthetic invalid reviewer response")),
        |_| {
            validation_error_persisted.set(true);
            Ok(())
        },
    )
    .unwrap();
    assert!(matches!(result, LifecycleReviewResult::Verdict(Err(_))));
    assert!(!validation_error_persisted.get());
    assert!(stale_review_dir.path().join("code-review-v1.json").exists());
}

/// Production boundary: destination-head invalidation hashes the integrated Git diff,
/// persists the new head, and removes prior review, QA, and spec receipts before PR
/// authorization. A reducer test cannot prove the Git evidence is bound to this event.
/// Uses a temporary local Git repository and lifecycle store; no provider, Docker, model,
/// or browser. Setup cost: one repository, two local commits, and a fixture store.
#[test]
fn integrated_destination_head_invalidates_prior_lifecycle_receipts() {
    let fixture = Fixture::new(40);
    let mut implementation = fixture.implementation();
    let repository = &implementation.task_repository;
    std::fs::write(repository.join("publication-baseline.txt"), "baseline\n").unwrap();
    git(repository, &["add", "-A"]);
    git(
        repository,
        &["commit", "-m", "fixture publication baseline"],
    );
    let base = git(repository, &["rev-parse", "HEAD"]);
    let changed_path = repository.join("integrated-change.txt");
    std::fs::write(&changed_path, "destination integration changed this task\n").unwrap();
    git(repository, &["add", "integrated-change.txt"]);
    git(
        repository,
        &["commit", "-m", "integrate destination update"],
    );
    let integrated_head = git(repository, &["rev-parse", "HEAD"]);
    let diff = git_bytes(
        repository,
        &["diff", "--binary", &format!("{base}...{integrated_head}")],
    );
    let expected_hash = format!("{:x}", Sha256::digest(diff));

    implementation.base_commit = base;
    implementation.verified_head = Some(integrated_head.clone());
    let (progress, _updates) = mpsc::channel();
    let runner = Runner {
        gh: "gh".into(),
        runtime_config_source: None,
        deadline: Instant::now() + Duration::from_secs(30),
        cancel: Arc::new(AtomicBool::new(false)),
        progress,
        authorization_verifier: None,
    };
    let state_dir = tempfile::tempdir().unwrap();

    assert!(
        reopen_if_publication_head_changed(
            &fixture.store,
            state_dir.path(),
            &implementation,
            &runner,
        )
        .unwrap()
    );

    let lifecycle = LifecycleStore::new(&fixture.store);
    let task = lifecycle.load_task(&fixture.task.task_uid).unwrap();
    assert_eq!(task.phase, TaskPhase::ReReview);
    assert_eq!(task.reviewed_code_head_sha, None);
    assert_eq!(
        task.implementation_sha256.as_deref(),
        Some(expected_hash.as_str())
    );
    assert!(task.code_review.is_none());
    assert!(task.runtime_qa.is_none());
    assert!(task.qa_execution.is_none());
    assert!(task.spec_reconciliation.is_none());
    assert_eq!(
        task.pr_work_item_uid.as_deref(),
        Some(fixture.work_uid.as_str())
    );

    let work = lifecycle.load_pr_preparation(&fixture.work_uid).unwrap();
    assert_eq!(
        work.status,
        PullRequestPreparationStatus::AwaitingAuthorization
    );
    assert!(work.provider_pr_url.is_none());
}

fn git(repository: &std::path::Path, args: &[&str]) -> String {
    String::from_utf8(git_bytes(repository, args))
        .unwrap()
        .trim()
        .to_owned()
}

fn git_bytes(repository: &std::path::Path, args: &[&str]) -> Vec<u8> {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.test",
        ])
        .args(args)
        .current_dir(repository)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}
