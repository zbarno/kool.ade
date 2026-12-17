use super::*;
use crate::persistence::harness_settings::{DetectedHarness, HarnessSettings, QA, WorkRoute};

/// Production boundary: independent CodeReviewer routing through
/// ImplementationQaHarness into RoutedHarness. Invariant: only a newer
/// authenticated proof on the captured QA provider/model route is adopted;
/// malformed review identity or changed route evidence cannot dispatch.
/// A unit predicate cannot establish the composed routing and evidence gate.
/// Dependencies: temporary local settings file; no external services. Setup
/// cost: low.
#[test]
fn expired_code_review_adopts_newer_same_pinned_route_evidence() {
    let now = crate::persistence::harness_settings::current_unix_ms();
    let settings = fresh_reviewer_settings(now);
    let fresh_probe = settings.discovered["pi"]
        .capability_snapshot
        .as_ref()
        .unwrap()
        .probe_id
        .clone();
    let mut old = reviewer_provenance(now);
    old.capability_probe_id = Some(uuid::Uuid::new_v4().hyphenated().to_string());
    old.capability_generation = Some(3);
    let settings_path = std::env::temp_dir().join(format!(
        "reviewer-route-refresh-{}.json",
        uuid::Uuid::new_v4()
    ));
    let calls = Arc::new(AtomicUsize::new(0));
    let harness = reviewer_harness(old, calls.clone());
    let (request, identity) = rendered_code_review_request();

    let (result, requested) =
        crate::app::dialogs::capture_cli_auto_refresh_request_for_test(|| {
            crate::persistence::harness_settings::with_settings_path(settings_path.clone(), || {
                crate::persistence::harness_settings::save(&settings).unwrap();
                crate::harness::with_uncontained_provider_test_execution(|| {
                    harness.execute_review(&request, &identity)
                })
            })
        });
    let _ = std::fs::remove_file(settings_path);

    assert!(requested);
    assert!(result.is_ok());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let adopted = harness.route_provenance(&request).unwrap();
    assert_eq!(
        adopted.capability_probe_id.as_deref(),
        Some(fresh_probe.as_str())
    );
    assert_eq!(adopted.capability_generation, Some(8));
    assert_eq!(adopted.selected_model.as_deref(), Some("selected-model"));
    assert_eq!(
        adopted.role,
        crate::execution::contract::HarnessRole::CodeReviewer
    );
    assert_eq!(adopted.work_category.as_deref(), Some(QA));
    assert_eq!(
        adopted.authentication_mode,
        Some(crate::execution::contract::current_authentication_mode(
            "pi"
        ))
    );
    let expected_profile = crate::execution::contract::profile_evidence_id_for_snapshot(
        "pi",
        Some("supported"),
        adopted.authentication_mode.unwrap(),
        crate::harness::ExecutionProfile::Worker,
    );
    assert_eq!(
        adopted.profile_evidence_id.as_deref(),
        Some(expected_profile.as_str())
    );
    assert!(adopted.capability_expires_at_unix_ms.unwrap() > now);
}

#[test]
fn reviewer_refresh_rejects_wrong_mode_category_identity_and_authentication() {
    let now = crate::persistence::harness_settings::current_unix_ms();
    let settings = fresh_reviewer_settings(now);
    let settings_path = std::env::temp_dir().join(format!(
        "reviewer-route-refresh-negative-{}.json",
        uuid::Uuid::new_v4()
    ));
    crate::persistence::harness_settings::with_settings_path(settings_path.clone(), || {
        crate::persistence::harness_settings::save(&settings).unwrap();

        let cases = ["mode", "category", "identity", "authentication"];
        for case in cases {
            let calls = Arc::new(AtomicUsize::new(0));
            let mut provenance = reviewer_provenance(now);
            let (mut request, mut identity) = rendered_code_review_request();
            match case {
                "mode" => request.mode = crate::harness::ExecutionMode::Investigation,
                "category" => {
                    provenance.work_category =
                        Some(crate::persistence::harness_settings::IMPLEMENTATION.into());
                }
                "identity" => {
                    identity.execution_id = uuid::Uuid::new_v4().hyphenated().to_string();
                }
                "authentication" => {
                    let current = provenance.authentication_mode.unwrap();
                    let changed = match current {
                        crate::execution::contract::AuthenticationModeV1::Environment => {
                            crate::execution::contract::AuthenticationModeV1::ProviderProfile
                        }
                        _ => crate::execution::contract::AuthenticationModeV1::Environment,
                    };
                    provenance.authentication_mode = Some(changed);
                    provenance.profile_evidence_id = Some(
                        crate::execution::contract::profile_evidence_id_for_snapshot(
                            "pi",
                            Some("supported"),
                            changed,
                            crate::harness::ExecutionProfile::Worker,
                        ),
                    );
                }
                _ => unreachable!(),
            }
            let harness = reviewer_harness(provenance, calls.clone());
            let result = crate::harness::with_uncontained_provider_test_execution(|| {
                harness.execute_review(&request, &identity)
            });
            assert!(
                result.is_err(),
                "{case} mismatch must block refresh adoption"
            );
            assert_eq!(
                calls.load(Ordering::SeqCst),
                0,
                "{case} mismatch dispatched"
            );
        }
    });
    let _ = std::fs::remove_file(settings_path);
}

fn reviewer_harness(
    provenance: crate::harness::HarnessRouteProvenance,
    calls: Arc<AtomicUsize>,
) -> ImplementationQaHarness {
    ImplementationQaHarness {
        implementation: Box::new(CountHarness(
            Arc::new(AtomicUsize::new(0)),
            "implementation",
        )),
        repair: None,
        qa: Box::new(RoutedHarness {
            inner: Box::new(CountHarness(calls, "supported")),
            harness_id: "pi".into(),
            model: Some("selected-model".into()),
            provenance: std::sync::RwLock::new(provenance),
            project_routes: Default::default(),
            task_routes: std::collections::BTreeMap::from([(
                QA.into(),
                WorkRoute {
                    harness: "pi".into(),
                    model: Some("selected-model".into()),
                },
            )]),
            validate_current_route: true,
        }),
    }
}

fn reviewer_provenance(now: u64) -> crate::harness::HarnessRouteProvenance {
    let auth = crate::execution::contract::current_authentication_mode("pi");
    crate::harness::HarnessRouteProvenance {
        provider_id: "pi".into(),
        role: crate::execution::contract::HarnessRole::CodeReviewer,
        work_category: Some(QA.into()),
        selected_model: Some("selected-model".into()),
        requested_model: Some("selected-model".into()),
        capability_probe_id: Some("synthetic-old-probe".into()),
        capability_generation: Some(2),
        authentication_mode: Some(auth),
        profile_evidence_id: Some(
            crate::execution::contract::profile_evidence_id_for_snapshot(
                "pi",
                Some("supported"),
                auth,
                crate::harness::ExecutionProfile::Worker,
            ),
        ),
        cli_version: Some("supported".into()),
        capability_expires_at_unix_ms: Some(now.saturating_sub(1)),
    }
}

fn fresh_reviewer_settings(now: u64) -> HarnessSettings {
    let auth = crate::execution::contract::current_authentication_mode("pi");
    let mut snapshot =
        crate::app::root::harness_selection::tests::routing::authentication::ready_snapshot("pi");
    snapshot.cli_version = Some("supported".into());
    snapshot.authentication_mode = auth;
    snapshot.manager_profile_id = crate::execution::contract::profile_evidence_id_for_snapshot(
        "pi",
        Some("supported"),
        auth,
        crate::harness::ExecutionProfile::Manager,
    );
    snapshot.worker_profile_id = crate::execution::contract::profile_evidence_id_for_snapshot(
        "pi",
        Some("supported"),
        auth,
        crate::harness::ExecutionProfile::Worker,
    );
    snapshot.probe_sequence = 8;
    HarnessSettings {
        discovered: std::collections::BTreeMap::from([(
            "pi".into(),
            DetectedHarness {
                status: "synthetic refreshed reviewer readiness".into(),
                version: Some("supported".into()),
                executable: Some("/synthetic/bin/pi".into()),
                diagnostic: None,
                ready: true,
                models: vec!["selected-model".into()],
                default_model: Some("selected-model".into()),
                model_catalog_fresh: true,
                configuration_required: false,
                implementation_available: false,
                capability_snapshot: Some(snapshot),
                checked_at_unix_ms: now,
                verified_at_unix_ms: None,
            },
        )]),
        ..HarnessSettings::default()
    }
}
