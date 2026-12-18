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

fn qa_correction_task() -> crate::core::lifecycle::TaskRecord {
    let lifecycle_uid = "00000000-0000-4000-8000-000000000060";
    let planning_uid = "00000000-0000-4000-8000-000000000061";
    let authorization = crate::core::lifecycle::QaCorrectionAuthorizationV1 {
        task_uid: lifecycle_uid.into(),
        approved_plan_sha256: "a".repeat(64),
        qa_run_id: "00000000-0000-4000-8000-000000000062".into(),
        report_sha256: "b".repeat(64),
        evidence_manifest_sha256: "c".repeat(64),
        review_receipt_uid: "00000000-0000-4000-8000-000000000063".into(),
        review_subject_sha256: "d".repeat(64),
        reviewed_head_sha: "e".repeat(40),
        reviewed_diff_sha256: "f".repeat(64),
        operator_decision_uid: "00000000-0000-4000-8000-000000000064".into(),
        operator_message_id: "synthetic-message".into(),
        operator_created_at_unix_ms: 100,
        operator_source_context_sha256: "1".repeat(64),
        direction_sha256: "2".repeat(64),
        authorized_at_revision: 4,
    };
    crate::core::lifecycle::TaskRecord {
        schema_version: 1,
        task_uid: lifecycle_uid.into(),
        feature_uid: "00000000-0000-4000-8000-000000000065".into(),
        planning_item_uid: Some(planning_uid.into()),
        task_spec_sha256: Some("3".repeat(64)),
        parent_task_uid: None,
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: Vec::new(),
        phase: crate::core::lifecycle::TaskPhase::Running,
        revision: 4,
        approved_plan_sha256: authorization.approved_plan_sha256.clone(),
        implementation_sha256: Some(authorization.reviewed_diff_sha256.clone()),
        reviewed_code_head_sha: Some(authorization.reviewed_head_sha.clone()),
        reviewed_code_subject_sha256: Some(authorization.review_subject_sha256.clone()),
        code_review: None,
        review_history: Vec::new(),
        repair_attempts: 0,
        consolidated_repair: None,
        corrective_plan: None,
        qa_correction_authorization: Some(authorization),
        runtime_qa: None,
        qa_execution: None,
        spec_reconciliation: None,
        spec_reconciliation_blocker: None,
        spec_reconciliation_proposal_sha256: None,
        spec_reconciliation_spec_sha256: None,
        spec_reconciliation_proposal_json: None,
        pr_work_item_uid: None,
    }
}
#[path = "author_identity_tests/approved_resume.rs"]
mod approved_resume;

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

#[test]
fn qa_correction_recovery_uses_the_saved_original_author_after_restart() {
    let root = tempfile::tempdir().unwrap();
    let head = "c".repeat(40);
    let report = br#"{"status":"complete"}"#;
    std::fs::write(root.path().join("verified-report.json"), report).unwrap();
    let author = identity(20);
    persist_verified_author_identity(root.path(), &head, report, &author).unwrap();

    let restarted_controller = IdentityHarness(identity(40));
    let recovered = load_saved_verified_author_identity(root.path(), &head).unwrap();
    assert_eq!(recovered.execution_id, author.execution_id);
    assert_eq!(recovered.session_id, author.session_id);
    assert_ne!(recovered.execution_id, restarted_controller.0.execution_id);
}

#[test]
fn qa_correction_saved_author_requires_the_same_report_and_head() {
    let root = tempfile::tempdir().unwrap();
    let report = br#"{"status":"complete"}"#;
    std::fs::write(root.path().join("verified-report.json"), report).unwrap();
    persist_verified_author_identity(root.path(), &"d".repeat(40), report, &identity(50)).unwrap();

    assert!(load_saved_verified_author_identity(root.path(), &"e".repeat(40)).is_err());
    std::fs::write(root.path().join("verified-report.json"), b"changed report").unwrap();
    assert!(load_saved_verified_author_identity(root.path(), &"d".repeat(40)).is_err());
}

#[test]
fn interrupted_qa_handoff_restores_original_author_only_for_matching_authorization() {
    let root = tempfile::tempdir().unwrap();
    let task = qa_correction_task();
    let planning_uid = task.planning_item_uid.as_deref().unwrap();
    let head = "9".repeat(40);
    let report = br#"{"status":"complete"}"#;
    let author = identity(80);
    persist_qa_correction_handoff(root.path(), &task, planning_uid, report, &author).unwrap();

    let mut stale_task = task.clone();
    stale_task
        .qa_correction_authorization
        .as_mut()
        .unwrap()
        .operator_decision_uid = "00000000-0000-4000-8000-000000000099".into();
    assert!(
        restore_qa_correction_author_identity(
            root.path(),
            &stale_task,
            planning_uid,
            &head,
            report,
        )
        .is_err()
    );

    restore_qa_correction_author_identity(root.path(), &task, planning_uid, &head, report).unwrap();
    assert!(load_saved_verified_author_identity(root.path(), &head).is_err());
    crate::artifacts::atomic_write_bytes(&root.path().join("verified-report.json"), report)
        .unwrap();
    let recovered = load_saved_verified_author_identity(root.path(), &head).unwrap();
    assert_eq!(recovered.execution_id, author.execution_id);
    assert_eq!(recovered.session_id, author.session_id);
}
