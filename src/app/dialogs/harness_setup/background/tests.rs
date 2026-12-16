use super::*;

#[cfg(unix)]
#[path = "tests/automatic_refresh.rs"]
mod automatic_refresh;

#[test]
fn startup_sweep_is_one_shot_and_later_sweeps_need_a_request() {
    // The app-start sweep always starts ...
    assert!(sweep_should_start(false, false));
    // ... and so does an explicit request after it has retired ...
    assert!(sweep_should_start(true, true));
    // ... but nothing is scheduled from elapsed time alone.
    assert!(!sweep_should_start(true, false));
    assert!(sweep_should_start(false, true));
}

#[test]
fn task_refresh_stays_pending_until_requested_work_is_retired() {
    assert!(
        task_refresh_pending(true, false),
        "request awaits worker start"
    );
    assert!(
        task_refresh_pending(false, true),
        "retained worker awaits join/publication"
    );
    assert!(
        !task_refresh_pending(false, false),
        "retired failure cannot wait forever"
    );
}

#[test]
fn an_inflight_scan_cannot_replace_changed_manual_path() {
    let mut settings = HarnessSettings::default();
    settings
        .manual_executable_paths
        .insert("pi".into(), "/new/pi".into());
    let scan = CompletedScan {
        started_at: 100,
        generation: 1,
        original_paths: BTreeMap::from([("pi".into(), "/old/pi".into())]),
        results: vec![ProbeResult {
            provider_id: "pi".into(),
            ..Default::default()
        }],
    };
    assert!(!merge_results(&mut settings, scan));
    assert_eq!(settings.manual_executable_paths["pi"], "/new/pi");
}

#[test]
fn failed_background_probe_does_not_delete_saved_routes() {
    let mut settings = HarnessSettings {
        default_harness: Some("pi".into()),
        ..Default::default()
    };
    settings.work_routes.insert(
        "implementation".into(),
        crate::persistence::harness_settings::WorkRoute {
            harness: "pi".into(),
            model: Some("chosen".into()),
        },
    );
    let scan = CompletedScan {
        started_at: 100,
        generation: 1,
        original_paths: BTreeMap::new(),
        results: vec![ProbeResult {
            provider_id: "pi".into(),
            diagnostic_code: Some(ProbeDiagnosticCode::InternalProbeFailure),
            ..Default::default()
        }],
    };
    assert!(!merge_results(&mut settings, scan));
    assert_eq!(settings.default_harness.as_deref(), Some("pi"));
    assert_eq!(
        settings.work_routes["implementation"].model.as_deref(),
        Some("chosen")
    );
}
