use super::safe_cargo_restore_command;

#[test]
fn locked_cargo_test_accepts_one_safe_filter() {
    assert!(safe_cargo_restore_command(
        "cargo test --locked --offline --lib issue_source"
    ));
    assert!(safe_cargo_restore_command(
        "cargo test --locked issue_source --lib"
    ));
    assert!(safe_cargo_restore_command(
        "cargo test --locked issue_source::tests --lib"
    ));
}

#[test]
fn cargo_restore_accepts_normal_and_repo_pinned_toolchain_forms() {
    assert!(safe_cargo_restore_command(
        "cargo test --locked --offline --no-run"
    ));
    assert!(safe_cargo_restore_command(
        "cargo +1.98.1 test --locked --offline --no-run"
    ));
}

#[test]
fn cargo_restore_rejects_other_toolchain_selectors_and_unsafe_flags() {
    for command in [
        "cargo +stable test --locked --offline --no-run",
        "cargo +1.98.0 test --locked --offline --no-run",
        "cargo +nightly test --locked --offline --no-run",
        "cargo +1.98.1 test --locked --offline --no-run --config net.offline=false",
        "cargo +1.98.1 test --locked --offline --no-run --manifest-path other/Cargo.toml",
        "cargo +1.98.1 test --locked --offline --no-run; cargo fetch",
    ] {
        assert!(!safe_cargo_restore_command(command), "{command}");
    }
}

#[test]
fn cargo_test_filter_is_single_locked_and_inert() {
    for command in [
        "cargo test issue_source --lib",
        "cargo test --locked issue_source other_filter --lib",
        "cargo check --locked issue_source",
        "cargo test --locked issue-source --lib",
        "cargo test --locked ::issue_source --lib",
        "cargo test --locked issue_source:: --lib",
        "cargo test --locked issue:source --lib",
        "cargo test -- --locked issue_source",
        "cargo test --locked -- issue_source",
        "cargo test --locked issue_source; curl example.com",
        "cargo test --locked --example issue_source",
        "cargo test --locked --bin issue_source",
        "cargo test --locked --test issue_source",
        "cargo test --locked --profile issue_source",
        "cargo test --locked --unknown-switch issue_source",
    ] {
        assert!(!safe_cargo_restore_command(command), "{command}");
    }
}
