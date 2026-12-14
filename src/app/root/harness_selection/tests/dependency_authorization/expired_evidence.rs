use super::*;

#[test]
fn expired_implementation_proof_is_typed_with_the_dispatch_route() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut provenance = test_route_provenance("pi");
    provenance.selected_model = Some("selected-model".into());
    provenance.requested_model = Some("selected-model".into());
    provenance.capability_expires_at_unix_ms = Some(0);
    let harness = RoutedHarness {
        inner: Box::new(CountHarness(calls.clone(), "supported")),
        harness_id: "pi".into(),
        model: Some("selected-model".into()),
        provenance,
    };

    let error = harness.execute(&request(None)).unwrap_err();
    let crate::error::AppError::ProviderCapabilityEvidenceExpired { binding, .. } = error else {
        panic!("Implementation pre-dispatch expiry should be typed")
    };
    assert_eq!(
        binding.role,
        crate::execution::contract::HarnessRole::Implementer
    );
    assert_eq!(binding.work_category, "implementation");
    assert_eq!(binding.selected_model, "selected-model");
    assert_eq!(binding.observed_at_unix_ms, 0);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn repair_route_expiry_and_auth_or_version_changes_require_explicit_resume() {
    let mut repair = test_route_provenance("pi");
    repair.role = crate::execution::contract::HarnessRole::RepairWorker;
    repair.work_category = Some("repair".into());
    repair.selected_model = Some("repair-model".into());
    repair.requested_model = Some("repair-model".into());
    repair.capability_expires_at_unix_ms = Some(0);
    let calls = Arc::new(AtomicUsize::new(0));
    let harness = RoutedHarness {
        inner: Box::new(CountHarness(calls.clone(), "supported")),
        harness_id: "pi".into(),
        model: Some("repair-model".into()),
        provenance: repair,
    };
    let error = harness.execute(&request(Some("repair"))).unwrap_err();
    let crate::error::AppError::ProviderCapabilityEvidenceExpired { binding, .. } = error else {
        panic!("Implementation-mode repair expiry should retain typed route identity")
    };
    assert_eq!(
        binding.role,
        crate::execution::contract::HarnessRole::RepairWorker
    );
    assert_eq!(binding.work_category, "repair");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let failure = crate::core::implementation::Failure::from_error(&anyhow::Error::new(
        crate::error::AppError::ProviderCapabilityEvidenceExpired {
            binding,
            proof: Box::new(crate::harness::CapabilityRefreshProofV1 {
                cli_version: "supported".into(),
                authentication_mode: crate::execution::contract::current_authentication_mode("pi"),
                profile_evidence_id: "repair-profile".into(),
            }),
        },
    ));
    assert_eq!(
        failure.recovery,
        crate::core::implementation::RecoveryDisposition::UserAction
    );
    assert!(failure.capability_refresh_binding.is_none());

    let mut version_changed = test_route_provenance("pi");
    version_changed.cli_version = Some("0.0.0".into());
    version_changed.profile_evidence_id = Some(
        crate::execution::contract::profile_evidence_id_for_snapshot(
            "pi",
            version_changed.cli_version.as_deref(),
            version_changed.authentication_mode.unwrap(),
            crate::harness::ExecutionProfile::Worker,
        ),
    );
    version_changed.capability_expires_at_unix_ms = Some(0);
    assert_resume_required(version_changed, None);

    let mut auth_changed = test_route_provenance("pi");
    let current = auth_changed.authentication_mode.unwrap();
    let changed = match current {
        crate::execution::contract::AuthenticationModeV1::Environment => {
            crate::execution::contract::AuthenticationModeV1::ProviderProfile
        }
        _ => crate::execution::contract::AuthenticationModeV1::Environment,
    };
    auth_changed.authentication_mode = Some(changed);
    auth_changed.profile_evidence_id = Some(
        crate::execution::contract::profile_evidence_id_for_snapshot(
            "pi",
            auth_changed.cli_version.as_deref(),
            changed,
            crate::harness::ExecutionProfile::Worker,
        ),
    );
    auth_changed.capability_expires_at_unix_ms = Some(0);
    assert_resume_required(auth_changed, None);
}

fn assert_resume_required(
    provenance: crate::harness::HarnessRouteProvenance,
    telemetry_phase: Option<&str>,
) {
    let calls = Arc::new(AtomicUsize::new(0));
    let harness = RoutedHarness {
        inner: Box::new(CountHarness(calls.clone(), "supported")),
        harness_id: "pi".into(),
        model: Some("selected-model".into()),
        provenance,
    };
    assert!(matches!(
        harness.execute(&request(telemetry_phase)),
        Err(crate::error::AppError::ProviderCapabilityMismatch { .. })
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

fn request(telemetry_phase: Option<&str>) -> crate::harness::PlanningRequest {
    let (progress_tx, _progress_rx) = std::sync::mpsc::channel();
    crate::harness::PlanningRequest {
        investigation_authorization: None,
        prompt_manifest: None,
        mode: crate::harness::ExecutionMode::Implementation,
        task_id: None,
        reasoning_level: "medium".into(),
        telemetry_phase: telemetry_phase.map(str::to_owned),
        repo_root: std::path::PathBuf::from("/synthetic/project"),
        runtime_config_source: None,
        prompt_body: String::new(),
        system_instructions: String::new(),
        timeout: std::time::Duration::from_secs(1),
        progress_tx,
        cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        execution_workspace: None,
        destination_sha: None,
        authorization_verifier: None,
        review_identity: None,
        selected_reference: None,
        planner_reference_context: None,
        computer_use: None,
    }
}
