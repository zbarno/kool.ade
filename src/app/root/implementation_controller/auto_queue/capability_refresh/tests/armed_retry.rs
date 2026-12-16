/// Production boundary: an armed discovery retry must remain Pending while its
/// coordinator owns a newer failed result, then accept the same route after a
/// valid snapshot is published. Test-only coordinator state is thread-local.
#[test]
fn armed_retry_waits_for_publication_after_a_newer_failed_scan() {
    use crate::{
        app::root::{Screen, board_tests},
        core::implementation::{Failure, RecoveryDisposition},
        persistence::harness_settings::{
            DetectedHarness, HarnessSettings, IMPLEMENTATION, WorkRoute,
        },
    };

    let mut app = board_tests::fixture();
    let ticket = {
        let Screen::Connected(project) = &mut app.screen else {
            unreachable!()
        };
        let ticket = project.task_documents[0].path.clone();
        project.state.harness_routes.routes.insert(
            IMPLEMENTATION.into(),
            WorkRoute {
                harness: "pi".into(),
                model: Some("pinned-model".into()),
            },
        );
        let snapshot = super::ready_snapshot();
        let mut failure = Failure::awaiting_capability_refresh_with_proof(
            "retrying expired typed proof",
            crate::harness::CapabilityRefreshBindingV1 {
                provider_id: "pi".into(),
                role: crate::execution::contract::HarnessRole::Implementer,
                work_category: IMPLEMENTATION.into(),
                selected_model: "pinned-model".into(),
                requested_model: Some("pinned-model".into()),
                observed_at_unix_ms: 1,
            },
            crate::harness::CapabilityRefreshProofV1 {
                cli_version: "1.0.0".into(),
                authentication_mode: snapshot.authentication_mode,
                profile_evidence_id: snapshot.worker_profile_id,
            },
        );
        failure.capability_refresh_retries = 1;
        failure.retry_after_unix_ms = None;
        project.queue.auto_build = true;
        project.queue.blocked.insert(ticket.clone(), failure);
        project
            .queue
            .bind_task_documents(&project.task_documents)
            .unwrap();
        project
            .queue
            .save(&project.state.planning_store.root)
            .unwrap();
        ticket
    };

    let settings_path = std::env::temp_dir().join(format!(
        "capability-refresh-pending-{}.json",
        uuid::Uuid::new_v4()
    ));
    let settings = |checked_at_unix_ms: u64,
                    ready: bool,
                    capability_snapshot: Option<
        crate::execution::contract::HarnessCapabilitySnapshotV1,
    >| HarnessSettings {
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
                status: "synthetic discovery result".into(),
                version: Some("1.0.0".into()),
                executable: Some("/synthetic/bin/pi".into()),
                diagnostic: if ready {
                    None
                } else {
                    Some("synthetic temporary probe failure".into())
                },
                ready,
                models: vec!["pinned-model".into()],
                default_model: Some("pinned-model".into()),
                model_catalog_fresh: ready,
                configuration_required: false,
                implementation_available: true,
                capability_snapshot,
                checked_at_unix_ms,
                verified_at_unix_ms: None,
            },
        )]),
        ..HarnessSettings::default()
    };
    let run_recovery = |app: &mut crate::app::root::KooladeApp, pending| {
        crate::persistence::harness_settings::with_settings_path(settings_path.clone(), || {
            crate::app::dialogs::with_cli_auto_refresh_in_flight_for_test(pending, || {
                let Screen::Connected(project) = &mut app.screen else {
                    unreachable!()
                };
                super::super::recoverable_tickets(project, &std::collections::BTreeSet::new())
            })
        })
    };

    let failed_scan_at = crate::persistence::harness_settings::current_unix_ms()
        .saturating_sub(10)
        .max(2);
    crate::persistence::harness_settings::with_settings_path(settings_path.clone(), || {
        crate::persistence::harness_settings::save(&settings(failed_scan_at, false, None)).unwrap();
    });
    assert!(run_recovery(&mut app, true).is_empty());
    {
        let Screen::Connected(project) = &mut app.screen else {
            unreachable!()
        };
        let waiting = project.queue.blocked.get(&ticket).unwrap();
        assert_eq!(
            waiting.recovery,
            RecoveryDisposition::AwaitCapabilityRefresh
        );
        assert_eq!(waiting.capability_refresh_retries, 1);
        assert!(!project.queue.in_flight.contains(&ticket));
        project
            .queue
            .blocked
            .get_mut(&ticket)
            .unwrap()
            .retry_after_unix_ms = None;
        project
            .queue
            .save(&project.state.planning_store.root)
            .unwrap();
    }

    let snapshot = super::ready_snapshot();
    let successful_scan_at = crate::persistence::harness_settings::current_unix_ms()
        .saturating_sub(10)
        .max(failed_scan_at.saturating_add(1));
    crate::persistence::harness_settings::with_settings_path(settings_path.clone(), || {
        crate::persistence::harness_settings::save(&settings(
            successful_scan_at,
            true,
            Some(snapshot),
        ))
        .unwrap();
    });
    assert!(run_recovery(&mut app, true).is_empty());
    {
        let Screen::Connected(project) = &mut app.screen else {
            unreachable!()
        };
        project
            .queue
            .blocked
            .get_mut(&ticket)
            .unwrap()
            .retry_after_unix_ms = None;
        project
            .queue
            .save(&project.state.planning_store.root)
            .unwrap();
    }
    assert_eq!(run_recovery(&mut app, false), vec![ticket.clone()]);
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    assert_eq!(
        project.queue.blocked[&ticket].recovery,
        RecoveryDisposition::AwaitCapabilityRefresh
    );
    assert!(!project.queue.in_flight.contains(&ticket));
    let _ = std::fs::remove_file(&settings_path);
}
