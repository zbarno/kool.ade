use super::*;

fn provider_error(category: crate::harness::HarnessFailureCategory) -> crate::error::AppError {
    crate::error::AppError::HarnessExecutionFailed {
        failure: Box::new(crate::harness::HarnessExecutionFailure {
            provider_id: "codex".into(),
            role: crate::execution::contract::HarnessRole::Implementer,
            mode: crate::harness::ExecutionMode::Implementation,
            target: Some("task-test".into()),
            category,
            provider_code: None,
            sanitized_message: "role-profile evidence is expired".into(),
            actionable_fix: Some("refresh eligibility".into()),
            retryable: false,
        }),
    }
}

#[test]
fn dependency_review_app_error_stops_and_preserves_request_detail() {
    let error = crate::error::AppError::Other(
        "Needs Attention: a specific dependency request needs review. serde needs approval".into(),
    );
    let failure = terminal_harness_failure(&error).unwrap();
    assert_eq!(failure.kind, FailureKind::ExternalPrerequisite);
    assert_eq!(failure.recovery, RecoveryDisposition::UserAction);
    assert!(failure.message.contains("serde needs approval"));
    assert!(failure.message.contains("Resume implementation"));
}

#[test]
fn failed_post_preparation_command_requests_output_and_capacity_action() {
    let error = crate::error::AppError::Other(
        "Needs Attention: offline command failed after preparation. Cargo dependency prepared."
            .into(),
    );
    let failure = terminal_harness_failure(&error).unwrap();
    assert_eq!(failure.kind, FailureKind::ExternalPrerequisite);
    assert_eq!(failure.recovery, RecoveryDisposition::UserAction);
    assert_eq!(
        failure.message,
        "Offline command failed after preparation. Cargo dependency prepared.\nInspect the command output and address build or capacity issues before Resume implementation."
    );
    assert_eq!(
        failure
            .message
            .matches("Inspect the command output")
            .count(),
        1
    );
    assert_eq!(
        failure.message.matches("build or capacity issues").count(),
        1
    );
    assert!(!failure.message.contains("Resolve the dependency request"));
    assert!(!failure.message.contains("authorization"));
}

#[test]
fn unrelated_needs_attention_error_keeps_bounded_recovery() {
    let error = crate::error::AppError::Other(
        "Needs Attention: the worker requested a resource that requires operator review.".into(),
    );
    assert!(terminal_harness_failure(&error).is_none());
}

#[test]
fn expired_profile_and_authorization_failures_stop_without_retry() {
    for category in [
        crate::harness::HarnessFailureCategory::UnsupportedProviderCapability,
        crate::harness::HarnessFailureCategory::Authentication,
    ] {
        let failure = terminal_harness_failure(&provider_error(category)).unwrap();
        assert_eq!(failure.recovery, RecoveryDisposition::UserAction);
        assert!(failure.message.contains("Resume implementation"));
        assert!(failure.message.contains("role-profile evidence is expired"));
    }
}

#[test]
fn ordinary_harness_failures_keep_bounded_recovery() {
    assert!(
        terminal_harness_failure(&provider_error(
            crate::harness::HarnessFailureCategory::ProviderUnavailable,
        ))
        .is_none()
    );
}

#[test]
fn pre_dispatch_expiry_enters_bounded_refresh_for_the_exact_implementation_route() {
    let binding = crate::harness::CapabilityRefreshBindingV1 {
        provider_id: "pi".into(),
        role: crate::execution::contract::HarnessRole::Implementer,
        work_category: "implementation".into(),
        selected_model: "worker-model".into(),
        requested_model: Some("worker-model".into()),
        observed_at_unix_ms: 42,
    };
    let proof = crate::harness::CapabilityRefreshProofV1 {
        cli_version: "1.0.0".into(),
        authentication_mode: crate::execution::contract::current_authentication_mode("pi"),
        profile_evidence_id: "profile-proof".into(),
    };
    let error = crate::error::AppError::ProviderCapabilityEvidenceExpired {
        binding: Box::new(binding.clone()),
        proof: Box::new(proof.clone()),
    };

    let failure = terminal_harness_failure(&error).unwrap();
    assert_eq!(failure.kind, FailureKind::ProviderCapabilityMismatch);
    assert_eq!(
        failure.recovery,
        RecoveryDisposition::AwaitCapabilityRefresh
    );
    assert_eq!(failure.capability_refresh_binding, Some(binding));
    assert_eq!(failure.capability_refresh_proof, Some(proof));
    assert!(failure.retry_after_unix_ms.is_some());
}
