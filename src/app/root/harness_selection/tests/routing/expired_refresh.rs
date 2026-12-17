use super::*;
use crate::harness::AiHarness;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct DispatchCounter(Arc<AtomicUsize>, Arc<std::sync::Mutex<Option<String>>>);

impl AiHarness for DispatchCounter {
    fn label(&self) -> String {
        "synthetic dispatch counter".into()
    }

    fn check_available(&self) -> Result<String, crate::error::AppError> {
        Ok("supported".into())
    }

    fn execute(
        &self,
        request: &crate::harness::PlanningRequest,
    ) -> Result<crate::harness::HarnessOutcome, crate::error::AppError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        *self.1.lock().unwrap() = Some(request.prompt_body.clone());
        Ok(crate::harness::HarnessOutcome {
            final_text: String::new(),
            envelope: None,
            stderr_tail: String::new(),
        })
    }
}

fn implementation_request() -> crate::harness::PlanningRequest {
    crate::harness::PlanningRequest {
        investigation_authorization: None,
        prompt_manifest: None,
        mode: crate::harness::ExecutionMode::Implementation,
        task_id: None,
        execution_workspace: None,
        destination_sha: None,
        authorization_verifier: None,
        reasoning_level: "medium".into(),
        telemetry_phase: None,
        repo_root: std::path::PathBuf::from("/synthetic/project"),
        runtime_config_source: None,
        prompt_body: "saved correction instructions and evidence".into(),
        system_instructions: String::new(),
        timeout: std::time::Duration::from_secs(1),
        progress_tx: std::sync::mpsc::channel().0,
        cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        review_identity: None,
        selected_reference: None,
        planner_reference_context: None,
        computer_use: None,
    }
}

/// Production boundary: a routed implementation dispatch after expired
/// evidence observes app-published readiness. Invariant: only a newer proof
/// for the same provider, model, role, authentication, and profile may proceed.
/// A route predicate alone cannot prove the dispatch gate uses that proof.
/// Dependencies: temporary local settings file and coordinator test override;
/// no external services. Setup cost: low.
#[test]
fn expired_dispatch_accepts_only_newer_same_route_readiness() {
    use crate::persistence::harness_settings::{DetectedHarness, HarnessSettings};

    let now = crate::persistence::harness_settings::current_unix_ms();
    let authentication_mode = crate::execution::contract::current_authentication_mode("pi");
    let proof = crate::harness::CapabilityRefreshProofV1 {
        cli_version: "supported".into(),
        authentication_mode,
        profile_evidence_id: crate::execution::contract::profile_evidence_id_for_snapshot(
            "pi",
            Some("supported"),
            authentication_mode,
            crate::harness::ExecutionProfile::Worker,
        ),
    };
    let mut snapshot = super::authentication::ready_snapshot("pi");
    snapshot.cli_version = Some(proof.cli_version.clone());
    snapshot.authentication_mode = proof.authentication_mode;
    snapshot.manager_profile_id = crate::execution::contract::profile_evidence_id_for_snapshot(
        "pi",
        Some(&proof.cli_version),
        proof.authentication_mode,
        crate::harness::ExecutionProfile::Manager,
    );
    snapshot.worker_profile_id = proof.profile_evidence_id.clone();
    snapshot.probe_sequence = 8;
    let settings = HarnessSettings {
        discovered: std::collections::BTreeMap::from([(
            "pi".into(),
            DetectedHarness {
                status: "synthetic refreshed readiness".into(),
                version: Some("supported".into()),
                executable: Some("/synthetic/bin/pi".into()),
                diagnostic: None,
                ready: true,
                models: vec!["selected-model".into()],
                default_model: Some("selected-model".into()),
                model_catalog_fresh: true,
                configuration_required: false,
                implementation_available: true,
                capability_snapshot: Some(snapshot),
                checked_at_unix_ms: now,
                verified_at_unix_ms: None,
            },
        )]),
        ..HarnessSettings::default()
    };
    let fresh_probe_id = settings.discovered["pi"]
        .capability_snapshot
        .as_ref()
        .unwrap()
        .probe_id
        .clone();
    let stale_probe_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let mut expired_settings = settings.clone();
    let old_detected = expired_settings.discovered.get_mut("pi").unwrap();
    old_detected.checked_at_unix_ms = now
        .saturating_sub(crate::persistence::harness_settings::DISCOVERY_FRESHNESS_MS)
        .saturating_sub(1);
    let stale_snapshot = old_detected.capability_snapshot.as_mut().unwrap();
    stale_snapshot.probe_sequence = 100;
    stale_snapshot.probe_id = stale_probe_id.clone();
    let mut revoked_settings = settings.clone();
    let old_authentication = revoked_settings.discovered["pi"]
        .capability_snapshot
        .as_ref()
        .unwrap()
        .authentication_mode;
    let revoked_authentication = match old_authentication {
        crate::execution::contract::AuthenticationModeV1::Environment => {
            crate::execution::contract::AuthenticationModeV1::ProviderProfile
        }
        _ => crate::execution::contract::AuthenticationModeV1::Environment,
    };
    let revoked_snapshot = revoked_settings
        .discovered
        .get_mut("pi")
        .unwrap()
        .capability_snapshot
        .as_mut()
        .unwrap();
    revoked_snapshot.authentication_mode = revoked_authentication;
    revoked_snapshot.probe_sequence = 9;
    revoked_snapshot.manager_profile_id =
        crate::execution::contract::profile_evidence_id_for_snapshot(
            "pi",
            Some("supported"),
            revoked_authentication,
            crate::harness::ExecutionProfile::Manager,
        );
    revoked_snapshot.worker_profile_id =
        crate::execution::contract::profile_evidence_id_for_snapshot(
            "pi",
            Some("supported"),
            revoked_authentication,
            crate::harness::ExecutionProfile::Worker,
        );
    let settings_path = std::env::temp_dir().join(format!(
        "same-route-readiness-{}.json",
        uuid::Uuid::new_v4()
    ));
    let calls = Arc::new(AtomicUsize::new(0));
    let dispatched_prompt = Arc::new(std::sync::Mutex::new(None));
    let provenance = crate::harness::HarnessRouteProvenance {
        provider_id: "pi".into(),
        role: crate::execution::contract::HarnessRole::Implementer,
        work_category: Some(crate::persistence::harness_settings::IMPLEMENTATION.into()),
        selected_model: Some("selected-model".into()),
        requested_model: Some("selected-model".into()),
        capability_probe_id: Some(stale_probe_id),
        capability_generation: Some(100),
        authentication_mode: Some(authentication_mode),
        profile_evidence_id: Some(proof.profile_evidence_id.clone()),
        cli_version: Some(proof.cli_version.clone()),
        capability_expires_at_unix_ms: Some(
            now.saturating_sub(std::time::Duration::from_secs(31 * 60).as_millis() as u64),
        ),
    };
    let harness = RoutedHarness {
        inner: Box::new(DispatchCounter(calls.clone(), dispatched_prompt.clone())),
        harness_id: "pi".into(),
        model: Some("selected-model".into()),
        provenance: std::sync::RwLock::new(provenance),
        project_routes: Default::default(),
        task_routes: std::collections::BTreeMap::from([(
            crate::persistence::harness_settings::IMPLEMENTATION.into(),
            crate::persistence::harness_settings::WorkRoute {
                harness: "pi".into(),
                model: Some("selected-model".into()),
            },
        )]),
        validate_current_route: true,
    };

    let (progress_tx, progress_rx) = std::sync::mpsc::channel();
    let mut request = implementation_request();
    request.task_id = Some("synthetic-existing-task".into());
    request.progress_tx = progress_tx;
    crate::persistence::harness_settings::with_settings_path(settings_path.clone(), || {
        crate::persistence::harness_settings::save(&expired_settings).unwrap();
    });
    let worker_settings_path = settings_path.clone();
    let worker = std::thread::spawn(move || {
        let ((harness, request, result), requested) =
            crate::app::dialogs::capture_cli_auto_refresh_request_for_test(|| {
                crate::persistence::harness_settings::with_settings_path(
                    worker_settings_path.clone(),
                    || {
                        crate::app::dialogs::with_cli_auto_refresh_in_flight_for_test(true, || {
                            let result = harness.execute(&request);
                            (harness, request, result)
                        })
                    },
                )
            });
        ((harness, request, result), requested)
    });
    let progress = progress_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("expired dispatch reports readiness refresh progress");
    assert!(
        progress
            .activity
            .as_deref()
            .is_some_and(|activity| activity.contains("Refreshing the selected CLI readiness"))
    );
    crate::persistence::harness_settings::with_settings_path(settings_path.clone(), || {
        crate::persistence::harness_settings::save(&settings).unwrap();
    });
    let ((mut harness, request, result), requested) = worker.join().unwrap();
    assert!(requested);
    assert!(result.is_ok());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        dispatched_prompt.lock().unwrap().as_deref(),
        Some("saved correction instructions and evidence")
    );
    let refreshed = harness.route_provenance(&request).unwrap();
    assert_eq!(refreshed.capability_generation, Some(8));
    assert_eq!(
        refreshed.capability_probe_id.as_deref(),
        Some(fresh_probe_id.as_str())
    );
    assert_eq!(refreshed.selected_model.as_deref(), Some("selected-model"));
    assert_eq!(refreshed.authentication_mode, Some(authentication_mode));
    assert_eq!(
        refreshed.profile_evidence_id.as_deref(),
        Some(proof.profile_evidence_id.as_str())
    );
    assert_eq!(harness.capability_refresh_proof(), Some(proof));
    assert!(refreshed.capability_expires_at_unix_ms.unwrap() > now);
    let revoked_result =
        crate::persistence::harness_settings::with_settings_path(settings_path.clone(), || {
            crate::persistence::harness_settings::save(&revoked_settings).unwrap();
            harness.execute(&request)
        });
    let _ = std::fs::remove_file(settings_path.clone());
    assert!(matches!(
        revoked_result,
        Err(crate::error::AppError::ProviderCapabilityMismatch { .. })
    ));
    crate::persistence::harness_settings::with_settings_path(settings_path.clone(), || {
        crate::persistence::harness_settings::save(&settings).unwrap();
        harness
            .task_routes
            .get_mut(crate::persistence::harness_settings::IMPLEMENTATION)
            .unwrap()
            .model = Some("revoked-task-model".into());
        assert!(matches!(
            harness.execute(&request),
            Err(crate::error::AppError::ProviderCapabilityMismatch { .. })
        ));
        harness.task_routes.clear();
        harness.project_routes.insert(
            crate::persistence::harness_settings::IMPLEMENTATION.into(),
            crate::persistence::harness_settings::WorkRoute {
                harness: "pi".into(),
                model: Some("selected-model".into()),
            },
        );
        assert!(harness.execute(&request).is_ok());
        harness
            .project_routes
            .get_mut(crate::persistence::harness_settings::IMPLEMENTATION)
            .unwrap()
            .model = Some("revoked-project-model".into());
        assert!(matches!(
            harness.execute(&request),
            Err(crate::error::AppError::ProviderCapabilityMismatch { .. })
        ));
    });
    let _ = std::fs::remove_file(settings_path);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}
