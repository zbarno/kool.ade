/// Production boundary: failed proof refresh through Auto queue recovery must
/// persist a blocker and leave the ticket excluded from dispatch. Route-state
/// tests alone cannot prove the production queue keeps this ticket blocked.
/// Uses local app/store state and synthetic provider metadata; no network or
/// Docker; moderate headless fixture setup.
#[test]
fn failed_capability_refresh_persists_blocker_and_keeps_ticket_undispatched() {
    use crate::{
        app::root::Screen,
        core::implementation::{Failure, RecoveryDisposition},
        persistence::harness_settings::{
            DetectedHarness, HarnessSettings, IMPLEMENTATION, WorkRoute,
        },
    };

    let mut app = crate::app::root::board_tests::fixture();
    let settings_path = std::env::temp_dir().join(format!(
        "capability-refresh-failed-{}.json",
        uuid::Uuid::new_v4()
    ));
    let settings = HarnessSettings {
        work_routes: std::collections::BTreeMap::from([(
            IMPLEMENTATION.into(),
            WorkRoute {
                harness: "pi".into(),
                model: Some("pinned-model".into()),
            },
        )]),
        discovered: std::collections::BTreeMap::from([(
            "pi".into(),
            DetectedHarness {
                verified_at_unix_ms: None,
                status: "pi selected; proof refresh failed".into(),
                version: Some("1.0.0".into()),
                executable: Some("/synthetic/bin/pi".into()),
                diagnostic: Some("synthetic capability probe failure".into()),
                ready: false,
                models: vec!["pinned-model".into()],
                default_model: Some("pinned-model".into()),
                model_catalog_fresh: false,
                configuration_required: false,
                implementation_available: true,
                checked_at_unix_ms: 1,
                capability_snapshot: None,
            },
        )]),
        ..HarnessSettings::default()
    };
    let ticket;
    {
        let Screen::Connected(project) = &mut app.screen else {
            unreachable!()
        };
        ticket = project.task_documents[0].path.clone();
        project.state.harness_routes.routes = settings.work_routes.clone();
        let binding = crate::harness::CapabilityRefreshBindingV1 {
            provider_id: "pi".into(),
            role: crate::execution::contract::HarnessRole::Implementer,
            work_category: IMPLEMENTATION.into(),
            selected_model: "pinned-model".into(),
            requested_model: Some("pinned-model".into()),
            observed_at_unix_ms: 1,
        };
        project.queue.auto_build = true;
        project.queue.blocked.insert(
            ticket.clone(),
            Failure::awaiting_capability_refresh("selected route proof expired", binding),
        );
        project
            .queue
            .blocked
            .get_mut(&ticket)
            .unwrap()
            .retry_after_unix_ms = None;
        project
            .queue
            .bind_task_documents(&project.task_documents)
            .unwrap();
        project
            .queue
            .save(&project.state.planning_store.root)
            .unwrap();
    }

    crate::persistence::harness_settings::with_settings_path(settings_path.clone(), || {
        crate::persistence::harness_settings::save(&settings).unwrap();
        app.advance_auto_queue();
    });
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let blocked = project
        .queue
        .blocked
        .get(&ticket)
        .expect("ticket stays blocked");
    assert_eq!(blocked.recovery, RecoveryDisposition::UserAction);
    assert!(
        blocked
            .message
            .contains("did not produce fresh valid capability proof")
    );
    assert!(!project.active_implementations.contains_key(&ticket));
    assert!(!project.queue.in_flight.contains(&ticket));
    let mut persisted =
        crate::core::implementation_queue::Queue::load(&project.state.planning_store.root).unwrap();
    persisted
        .bind_task_documents(&project.task_documents)
        .unwrap();
    assert_eq!(persisted.blocked.get(&ticket), Some(blocked));
    let _ = std::fs::remove_file(settings_path);
}

/// Production boundary: a failed eligibility check for an expired, valid
/// Implementer proof arms one durable discovery retry without dispatch. The
/// saved queue is reloaded to prove retry count and backoff survive restart.
/// Synthetic settings and local queue only; no Docker/network; moderate setup.
#[test]
fn failed_typed_implementer_proof_arms_one_persisted_discovery_retry() {
    use crate::{
        app::root::{Screen, board_tests},
        core::implementation::Failure,
        persistence::harness_settings::{IMPLEMENTATION, WorkRoute},
    };

    let mut app = board_tests::fixture();
    let (ticket, root, settings) = {
        let Screen::Connected(project) = &mut app.screen else {
            unreachable!()
        };
        let ticket = project.task_documents[0].path.clone();
        let root = project.state.planning_store.root.clone();
        let binding = crate::harness::CapabilityRefreshBindingV1 {
            provider_id: "pi".into(),
            role: crate::execution::contract::HarnessRole::Implementer,
            work_category: IMPLEMENTATION.into(),
            selected_model: "pinned-model".into(),
            requested_model: Some("pinned-model".into()),
            observed_at_unix_ms: 1,
        };
        let snapshot = super::ready_snapshot();
        project.state.harness_routes.routes.insert(
            IMPLEMENTATION.into(),
            WorkRoute {
                harness: "pi".into(),
                model: Some("pinned-model".into()),
            },
        );
        project.queue.auto_build = true;
        project.queue.blocked.insert(
            ticket.clone(),
            Failure::awaiting_capability_refresh_with_proof(
                "expired typed proof",
                binding,
                crate::harness::CapabilityRefreshProofV1 {
                    cli_version: "1.0.0".into(),
                    authentication_mode: snapshot.authentication_mode,
                    profile_evidence_id: snapshot.worker_profile_id.clone(),
                },
            ),
        );
        project
            .queue
            .blocked
            .get_mut(&ticket)
            .unwrap()
            .retry_after_unix_ms = None;
        project
            .queue
            .bind_task_documents(&project.task_documents)
            .unwrap();
        project.queue.save(&root).unwrap();

        let settings = crate::persistence::harness_settings::HarnessSettings {
            work_routes: project.state.harness_routes.routes.clone(),
            discovered: std::collections::BTreeMap::from([(
                "pi".into(),
                crate::persistence::harness_settings::DetectedHarness {
                    verified_at_unix_ms: None,
                    status: "synthetic refresh failure".into(),
                    version: Some("1.0.0".into()),
                    executable: Some("/synthetic/bin/pi".into()),
                    diagnostic: Some("synthetic probe failure".into()),
                    ready: true,
                    models: vec!["pinned-model".into()],
                    default_model: Some("pinned-model".into()),
                    model_catalog_fresh: false,
                    configuration_required: false,
                    implementation_available: true,
                    checked_at_unix_ms: 1,
                    capability_snapshot: Some(snapshot),
                },
            )]),
            ..Default::default()
        };
        (ticket, root, settings)
    };

    let settings_path = std::env::temp_dir().join(format!(
        "capability-refresh-retry-{}.json",
        uuid::Uuid::new_v4()
    ));
    let ((), discovery_requested) =
        crate::app::dialogs::capture_cli_auto_refresh_request_for_test(|| {
            crate::persistence::harness_settings::with_settings_path(settings_path.clone(), || {
                crate::persistence::harness_settings::save(&settings).unwrap();
                app.advance_auto_queue();
            });
        });
    assert!(discovery_requested, "the durable retry arms CLI discovery");

    {
        let Screen::Connected(project) = &mut app.screen else {
            unreachable!()
        };
        let failure = project.queue.blocked.get(&ticket).unwrap();
        assert_eq!(failure.capability_refresh_retries, 1);
        assert!(failure.retry_after_unix_ms.is_some());
        assert_eq!(
            failure.recovery,
            crate::core::implementation::RecoveryDisposition::AwaitCapabilityRefresh
        );
        assert!(!project.active_implementations.contains_key(&ticket));
        assert!(!project.queue.in_flight.contains(&ticket));
        project.queue = crate::core::implementation_queue::Queue::load(&root).unwrap();
        project
            .queue
            .bind_task_documents(&project.task_documents)
            .unwrap();
        let restored = project.queue.blocked.get_mut(&ticket).unwrap();
        assert_eq!(restored.capability_refresh_retries, 1);
        restored.retry_after_unix_ms = None;
        project.queue.save(&root).unwrap();
    }

    let ((), second_discovery_requested) =
        crate::app::dialogs::capture_cli_auto_refresh_request_for_test(|| {
            crate::persistence::harness_settings::with_settings_path(settings_path.clone(), || {
                app.advance_auto_queue()
            });
        });
    assert!(
        !second_discovery_requested,
        "discovery retry is bounded to one"
    );
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let escalated = project.queue.blocked.get(&ticket).unwrap();
    assert_eq!(
        escalated.recovery,
        crate::core::implementation::RecoveryDisposition::UserAction
    );
    assert_eq!(escalated.capability_refresh_retries, 1);
    assert!(!project.active_implementations.contains_key(&ticket));
    let _ = std::fs::remove_file(settings_path);
}
