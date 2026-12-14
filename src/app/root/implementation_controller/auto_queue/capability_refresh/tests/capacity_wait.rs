use super::*;

// Production boundary: Auto queue must keep the exact refresh binding durable
// while capacity is full, then reject a route change before dispatch. A queue
// reducer test cannot cover the next-tick settings reload and persistence.
// Synthetic local app/settings state only; no network or Docker; moderate fixture.
#[test]
fn capability_binding_survives_capacity_wait_and_changed_route_fails_closed() {
    use crate::{
        app::root::Screen,
        core::implementation::{Failure, RecoveryDisposition},
        execution::contract::HarnessRole,
        persistence::harness_settings::{
            DetectedHarness, HarnessSettings, IMPLEMENTATION, WorkRoute,
        },
    };

    let _shield = crate::core::gitops::test_support::shield("capability-capacity-wait");
    let mut app = crate::app::root::board_tests::fixture();
    let (ticket, store_root) = {
        let Screen::Connected(project) = &mut app.screen else {
            unreachable!()
        };
        (
            project.task_documents[0].path.clone(),
            project.state.planning_store.root.clone(),
        )
    };
    let now = crate::persistence::harness_settings::current_unix_ms();
    let mut settings = HarnessSettings {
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
                verified_at_unix_ms: Some(now),
                status: "pi ready".into(),
                version: Some("1.0.0".into()),
                executable: Some("/synthetic/bin/pi".into()),
                diagnostic: None,
                ready: true,
                models: vec!["pinned-model".into()],
                default_model: Some("pinned-model".into()),
                model_catalog_fresh: true,
                configuration_required: false,
                implementation_available: true,
                checked_at_unix_ms: now,
                capability_snapshot: Some(ready_snapshot()),
            },
        )]),
        ..HarnessSettings::default()
    };
    let snapshot = settings.discovered["pi"]
        .capability_snapshot
        .as_ref()
        .unwrap();
    let failure = Failure::awaiting_capability_refresh_with_proof(
        "refresh selected route",
        crate::harness::CapabilityRefreshBindingV1 {
            provider_id: "pi".into(),
            role: HarnessRole::Implementer,
            work_category: IMPLEMENTATION.into(),
            selected_model: "pinned-model".into(),
            requested_model: Some("pinned-model".into()),
            observed_at_unix_ms: 1,
        },
        crate::harness::CapabilityRefreshProofV1 {
            cli_version: "1.0.0".into(),
            authentication_mode: snapshot.authentication_mode,
            profile_evidence_id: snapshot.worker_profile_id.clone(),
        },
    );
    {
        let Screen::Connected(project) = &mut app.screen else {
            unreachable!()
        };
        project.state.harness_routes.routes = settings.work_routes.clone();
        project.queue.auto_build = true;
        project.queue.running = true;
        project.queue.max_parallel = 1;
        project.task_documents[0]
            .text
            .push_str("\n\n## Affected files and components\n- src/ticket.rs\n");
        project.task_documents[1]
            .text
            .push_str("\n\n## Affected files and components\n- src/busy.rs\n");
        project.queue.blocked.insert(ticket.clone(), failure);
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
        project.queue.save(&store_root).unwrap();
        // Use a real visible task path: an unknown active path blocks every
        // candidate because its file scope cannot be compared safely.
        let busy_ticket = project.task_documents[1].path.clone();
        project.active_implementations.insert(
            busy_ticket,
            crate::core::implementation::Controller::idle_fixture(),
        );
    }

    let settings_path = std::env::temp_dir().join(format!(
        "capability-capacity-wait-{}.json",
        uuid::Uuid::new_v4()
    ));
    crate::persistence::harness_settings::with_settings_path(settings_path.clone(), || {
        crate::persistence::harness_settings::save(&settings).unwrap();
        app.advance_auto_queue();

        {
            let Screen::Connected(project) = &mut app.screen else {
                unreachable!()
            };
            let waiting = project
                .queue
                .blocked
                .get(&ticket)
                .expect("binding retained");
            assert_eq!(
                waiting.recovery,
                RecoveryDisposition::AwaitCapabilityRefresh
            );
            assert!(project.queue.waiting_for_capacity.contains(&ticket));
            assert_eq!(project.queue.recovery_attempts.get(&ticket), None);
            let mut persisted =
                crate::core::implementation_queue::Queue::load(&store_root).unwrap();
            persisted
                .bind_task_documents(&project.task_documents)
                .unwrap();
            assert_eq!(persisted.blocked.get(&ticket), Some(waiting));
            project
                .active_implementations
                .remove(&project.task_documents[1].path);
        }

        settings.work_routes.get_mut(IMPLEMENTATION).unwrap().model = Some("other-model".into());
        settings
            .discovered
            .get_mut("pi")
            .unwrap()
            .models
            .push("other-model".into());
        if let Screen::Connected(project) = &mut app.screen {
            project.state.harness_routes.routes = settings.work_routes.clone();
        }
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
    assert!(blocked.message.contains("route or model changed"));
    assert!(!project.active_implementations.contains_key(&ticket));
    assert!(!project.queue.in_flight.contains(&ticket));
    let _ = std::fs::remove_file(settings_path);
}
