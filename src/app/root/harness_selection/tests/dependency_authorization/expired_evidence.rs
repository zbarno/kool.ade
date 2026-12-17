use super::*;

#[path = "expired_evidence/reviewer_refresh.rs"]
mod reviewer_refresh;

struct SlowAvailabilityHarness(Arc<AtomicUsize>);

impl crate::harness::AiHarness for SlowAvailabilityHarness {
    fn label(&self) -> String {
        "slow synthetic readiness check".into()
    }

    fn check_available(&self) -> Result<String, crate::error::AppError> {
        std::thread::sleep(std::time::Duration::from_millis(100));
        Ok("supported".into())
    }

    fn execute(
        &self,
        _: &crate::harness::PlanningRequest,
    ) -> Result<crate::harness::HarnessOutcome, crate::error::AppError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(crate::harness::HarnessOutcome {
            final_text: String::new(),
            envelope: None,
            stderr_tail: String::new(),
        })
    }
}

#[test]
fn availability_check_crossing_expiry_blocks_provider_dispatch() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut provenance = test_route_provenance("pi");
    provenance.selected_model = Some("selected-model".into());
    provenance.requested_model = Some("selected-model".into());
    provenance.capability_expires_at_unix_ms =
        Some(crate::persistence::harness_settings::current_unix_ms().saturating_add(20));
    let harness = RoutedHarness {
        inner: Box::new(SlowAvailabilityHarness(calls.clone())),
        harness_id: "pi".into(),
        model: Some("selected-model".into()),
        provenance: std::sync::RwLock::new(provenance),
        project_routes: Default::default(),
        task_routes: Default::default(),
        validate_current_route: false,
    };
    let error = crate::app::dialogs::with_cli_auto_refresh_in_flight_for_test(false, || {
        harness.execute(&request(None)).unwrap_err()
    });
    assert!(matches!(
        error,
        crate::error::AppError::ProviderCapabilityEvidenceExpired { .. }
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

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
        provenance: std::sync::RwLock::new(provenance),
        project_routes: Default::default(),
        task_routes: Default::default(),
        validate_current_route: false,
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
fn repair_expiry_recovers_but_changed_auth_or_version_requires_resume() {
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
        provenance: std::sync::RwLock::new(repair),
        project_routes: Default::default(),
        task_routes: Default::default(),
        validate_current_route: false,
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
        crate::core::implementation::RecoveryDisposition::AwaitCapabilityRefresh
    );
    assert_eq!(
        failure
            .capability_refresh_binding
            .as_ref()
            .unwrap()
            .work_category,
        crate::persistence::harness_settings::REPAIR
    );
    assert!(failure.capability_refresh_proof.is_some());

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

#[test]
fn only_exact_read_only_code_review_dispatch_gets_typed_expiry() {
    let mut provenance = test_route_provenance("pi");
    provenance.role = crate::execution::contract::HarnessRole::CodeReviewer;
    provenance.work_category = Some(crate::persistence::harness_settings::QA.into());
    provenance.selected_model = Some("selected-model".into());
    provenance.requested_model = Some("selected-model".into());
    provenance.capability_expires_at_unix_ms = Some(0);
    provenance.profile_evidence_id = Some(
        crate::execution::contract::profile_evidence_id_for_snapshot(
            "pi",
            Some("supported"),
            provenance.authentication_mode.unwrap(),
            provenance.role.harness_mode().profile(),
        ),
    );
    let calls = Arc::new(AtomicUsize::new(0));
    let qa_route = RoutedHarness {
        inner: Box::new(CountHarness(calls.clone(), "supported")),
        harness_id: "pi".into(),
        model: Some("selected-model".into()),
        provenance: std::sync::RwLock::new(provenance),
        project_routes: Default::default(),
        task_routes: Default::default(),
        validate_current_route: false,
    };
    let harness = ImplementationQaHarness {
        implementation: Box::new(CountHarness(
            Arc::new(AtomicUsize::new(0)),
            "implementation",
        )),
        qa: Box::new(qa_route),
        repair: None,
    };
    let (request, identity) = rendered_code_review_request();
    let provenance = harness.route_provenance(&request).unwrap();
    assert_eq!(
        provenance.role,
        crate::execution::contract::HarnessRole::CodeReviewer
    );
    assert_eq!(
        provenance.work_category.as_deref(),
        Some(crate::persistence::harness_settings::QA)
    );
    assert_eq!(provenance.provider_id, "pi");
    assert_eq!(provenance.selected_model.as_deref(), Some("selected-model"));
    let error = crate::harness::with_uncontained_provider_test_execution(|| {
        harness.execute_review(&request, &identity)
    })
    .unwrap_err();
    let crate::error::AppError::ProviderCapabilityEvidenceExpired { binding, proof } = error else {
        panic!("Exact CodeReviewer expiry should retain typed route evidence")
    };
    assert_eq!(
        binding.role,
        crate::execution::contract::HarnessRole::CodeReviewer
    );
    assert_eq!(
        binding.work_category,
        crate::persistence::harness_settings::QA
    );
    let failure = crate::core::implementation::Failure::awaiting_capability_refresh_with_proof(
        "expired review proof",
        *binding,
        *proof,
    );
    assert_eq!(
        failure.recovery,
        crate::core::implementation::RecoveryDisposition::AwaitCapabilityRefresh
    );
    assert!(matches!(
        crate::harness::with_uncontained_provider_test_execution(|| harness.execute(&request)),
        Err(crate::error::AppError::ProviderCapabilityEvidenceExpired { .. })
    ));
    assert!(matches!(
        crate::harness::with_uncontained_provider_test_execution(|| {
            harness.execute_with_model(&request, Some("selected-model"))
        }),
        Err(crate::error::AppError::ProviderCapabilityEvidenceExpired { .. })
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn code_review_expiry_without_review_phase_stays_user_action() {
    let mut provenance = test_route_provenance("pi");
    provenance.role = crate::execution::contract::HarnessRole::CodeReviewer;
    provenance.work_category = Some(crate::persistence::harness_settings::QA.into());
    provenance.capability_expires_at_unix_ms = Some(0);
    let calls = Arc::new(AtomicUsize::new(0));
    let harness = RoutedHarness {
        inner: Box::new(CountHarness(calls.clone(), "supported")),
        harness_id: "pi".into(),
        model: Some("selected-model".into()),
        provenance: std::sync::RwLock::new(provenance),
        project_routes: Default::default(),
        task_routes: Default::default(),
        validate_current_route: false,
    };
    let mut request = request(Some("runtime_qa_review"));
    request.mode = crate::harness::ExecutionMode::ReadOnlyAnalysis;
    assert!(matches!(
        harness.execute(&request),
        Err(crate::error::AppError::ProviderCapabilityMismatch { .. })
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn read_only_expiry_without_the_code_reviewer_role_stays_user_action() {
    let mut provenance = test_route_provenance("pi");
    provenance.capability_expires_at_unix_ms = Some(0);
    let calls = Arc::new(AtomicUsize::new(0));
    let harness = RoutedHarness {
        inner: Box::new(CountHarness(calls.clone(), "supported")),
        harness_id: "pi".into(),
        model: Some("selected-model".into()),
        provenance: std::sync::RwLock::new(provenance),
        project_routes: Default::default(),
        task_routes: Default::default(),
        validate_current_route: false,
    };
    let (request, identity) = rendered_code_review_request();
    assert!(matches!(
        crate::harness::with_uncontained_provider_test_execution(
            || harness.execute_review(&request, &identity)
        ),
        Err(crate::error::AppError::ProviderCapabilityMismatch { .. })
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

fn rendered_code_review_request() -> (
    crate::harness::PlanningRequest,
    crate::harness::ReviewExecutionIdentity,
) {
    use crate::harness::prompt_catalog::{
        EvidenceConfidentiality, EvidenceItem, EvidenceOrigin, PromptRole, RoleInputV1,
        RolePayloadV1,
    };
    let reviewer = uuid::Uuid::new_v4().hyphenated().to_string();
    let reviewer_session = uuid::Uuid::new_v4().hyphenated().to_string();
    let author = uuid::Uuid::new_v4().hyphenated().to_string();
    let author_session = uuid::Uuid::new_v4().hyphenated().to_string();
    let role = PromptRole::CodeReviewer;
    let rendered = crate::harness::prompt_catalog::render(&RoleInputV1 {
        role,
        workspace_uid: "synthetic-workspace".into(),
        feature_uid: "synthetic-feature".into(),
        task_uid: Some("synthetic-task".into()),
        original_goal: "Review the verified synthetic change".into(),
        approved_spec_ref: Some("approved-task-specification".into()),
        approved_spec_hash: Some("a".repeat(64)),
        decision_refs: Vec::new(),
        evidence_manifest: vec![EvidenceItem {
            id: "verified-test-report-0".into(),
            workspace_uid: "synthetic-workspace".into(),
            origin: EvidenceOrigin::Application,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: "validated verification report".into(),
            content: "synthetic verification passed".into(),
        }],
        execution_policy_ref: "code-review/read-only-immutable-diff/v1".into(),
        output_schema_version: role.output_schema_version().into(),
        payload: RolePayloadV1::Review {
            subject_revision: "base...head".into(),
            subject_hash: "b".repeat(64),
            author_run_id: author,
            reviewer_run_id: reviewer.clone(),
            author_session_id: Some(author_session),
            reviewer_session_id: Some(reviewer_session.clone()),
            requirements_matrix: vec!["Synthetic requirement".into()],
            explicit_exclusions: Vec::new(),
        },
    })
    .unwrap();
    let (progress_tx, _progress_rx) = std::sync::mpsc::channel();
    let identity = crate::harness::ReviewExecutionIdentity {
        execution_id: reviewer,
        session_id: reviewer_session,
        runtime_qa_screenshot_review: None,
    };
    let request = crate::harness::PlanningRequest {
        investigation_authorization: None,
        mode: crate::harness::ExecutionMode::ReadOnlyAnalysis,
        task_id: Some("synthetic-task".into()),
        execution_workspace: None,
        destination_sha: None,
        authorization_verifier: None,
        prompt_manifest: Some(rendered.manifest),
        reasoning_level: "high".into(),
        telemetry_phase: Some("independent_code_review".into()),
        repo_root: std::path::PathBuf::from("/synthetic/project"),
        runtime_config_source: None,
        prompt_body: rendered.user,
        system_instructions: rendered.system,
        timeout: std::time::Duration::from_secs(1),
        progress_tx,
        cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        review_identity: Some(identity.clone()),
        selected_reference: None,
        planner_reference_context: None,
        computer_use: None,
    };
    (request, identity)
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
        provenance: std::sync::RwLock::new(provenance),
        project_routes: Default::default(),
        task_routes: Default::default(),
        validate_current_route: false,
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
