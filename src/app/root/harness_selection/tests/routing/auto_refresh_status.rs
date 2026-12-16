use super::*;

/// nextest runs this case in its own process so the app-wide refresh
/// coordinator starts idle. This exercises the production status-only route:
/// stale evidence must fail closed without arming new discovery work.
#[test]
fn stale_capability_status_does_not_rearm_auto_refresh() {
    use crate::persistence::harness_settings::{
        DetectedHarness, HarnessSettings, IMPLEMENTATION, WorkRoute,
    };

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
                status: "pi ready".into(),
                version: Some("1.0.0".into()),
                executable: Some("/synthetic/bin/pi".into()),
                diagnostic: None,
                ready: true,
                models: vec!["pinned-model".into()],
                default_model: Some("pinned-model".into()),
                model_catalog_fresh: false,
                configuration_required: false,
                implementation_available: true,
                checked_at_unix_ms: 1,
                verified_at_unix_ms: None,
                capability_snapshot: None,
            },
        )]),
        ..HarnessSettings::default()
    };
    let binding = crate::harness::CapabilityRefreshBindingV1 {
        provider_id: "pi".into(),
        role: crate::execution::contract::HarnessRole::Implementer,
        work_category: IMPLEMENTATION.into(),
        selected_model: "pinned-model".into(),
        requested_model: Some("pinned-model".into()),
        observed_at_unix_ms: 1,
    };
    let path = std::env::temp_dir().join(format!(
        "capability-refresh-status-{}.json",
        uuid::Uuid::new_v4()
    ));

    crate::persistence::harness_settings::with_settings_path(path.clone(), || {
        crate::persistence::harness_settings::save(&settings).unwrap();
        assert!(
            !crate::app::dialogs::cli_auto_refresh_in_flight(),
            "nextest process isolation should start with an idle refresh coordinator"
        );
        assert_eq!(
            capability_refresh_route_state(&binding, &Default::default(), &Default::default()),
            CapabilityRefreshRouteState::Failed
        );
        assert!(
            !crate::app::dialogs::cli_auto_refresh_in_flight(),
            "status-only route resolution must not request a new refresh"
        );
    });
    let _ = std::fs::remove_file(path);
}
