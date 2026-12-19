use super::*;

/// Production boundary: the reviewed-source gate must not credit a guarded
/// macro-expression prefix or lose a complete leading `thread_local!` item.
/// Parser tests cannot prove this result is used against the reviewed Git
/// source. Setup is a temporary local Git fixture; Git only, no Docker,
/// network, or test command.
#[test]
fn reviewed_source_gate_rejects_guarded_macro_continuations_and_keeps_macro_items() {
    let (fixture, head) = reviewed_fixture();
    let repo = fixture.path();
    let current = repo.join("src/primary.rs");
    let runner = runner();
    for source in [
        "pub fn primary() { #[cfg(test)] vec![1].clear(); }\n",
        "pub fn primary() { #[cfg(test)] helper! {}.clear(); }\n",
        "pub fn primary() { #[cfg(test)] if true {}.then(|| {}); }\n",
    ] {
        std::fs::write(&current, source).unwrap();
        assert!(!crate::core::implementation::verification::prepare::attempts::verify::new_rust_tests::required_source::changed_from_reviewed(
            repo,
            &runner,
            &head,
            "src/primary.rs",
        ));
    }

    std::fs::write(
        &current,
        "#[cfg(test)] thread_local! { static SLOT: u8 = 1; }\npub fn primary() {}\n",
    )
    .unwrap();
    assert!(!crate::core::implementation::verification::prepare::attempts::verify::new_rust_tests::required_source::changed_from_reviewed(
        repo,
        &runner,
        &head,
        "src/primary.rs",
    ));
}
