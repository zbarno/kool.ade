use super::*;
use crate::persistence::experimental_features;

#[test]
fn experimental_confirmation_handles_input_above_workspace_settings() {
    // Production boundary: Workspace Settings, nested egui input routing, and
    // local experimental preference persistence. A settings validator alone
    // cannot prove the confirmation receives input above the Settings backdrop.
    // The board fixture uses a disposable local Git repo and requires no Docker,
    // provider, or desktop server.
    let directory = tempfile::tempdir().unwrap();
    let mut environment = crate::test_support::ProcessEnvironmentGuard::new();
    environment.set("KOOLADE_HOME", directory.path());
    let mut app = fixture();
    let ctx = egui::Context::default();
    let size = egui::vec2(2000.0, 1440.0);
    let opt_in = "Enable experimental features on this machine";
    let confirmation = "Confirm experimental mode";

    click_text_at(&mut app, &ctx, "Settings", size);
    click_text_at(&mut app, &ctx, "Execution Environments", size);
    let shown = click_text_at(&mut app, &ctx, opt_in, size);
    assert!(text_position(&shown, confirmation).is_some());
    assert!(!experimental_features::load().0.enabled);

    let cancelled = click_text_at(&mut app, &ctx, "Cancel", size);
    assert!(text_position(&cancelled, confirmation).is_none());
    assert!(text_position(&cancelled, "Workspace settings").is_some());
    assert!(!experimental_features::load().0.enabled);

    click_text_at(&mut app, &ctx, opt_in, size);
    frame_at(
        &mut app,
        &ctx,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }],
        size,
    );
    let escaped = frame_at(&mut app, &ctx, vec![], size);
    assert!(text_position(&escaped, confirmation).is_none());
    assert!(text_position(&escaped, "Workspace settings").is_some());
    assert!(!experimental_features::load().0.enabled);

    click_text_at(&mut app, &ctx, opt_in, size);
    let approved = click_text_at(
        &mut app,
        &ctx,
        "I understand — enable on this machine",
        size,
    );
    assert!(text_position(&approved, confirmation).is_none());
    assert!(text_position(&approved, "Workspace settings").is_some());
    let (settings, error) = experimental_features::load();
    assert!(error.is_none());
    assert!(settings.enabled && settings.confirmed_at_unix_ms.is_some());
    assert!(settings.enabled_features.is_empty());
}
