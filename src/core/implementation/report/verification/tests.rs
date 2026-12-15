use super::validate_verification_commands;

#[test]
fn rejects_broker_calls_at_scoped_command_positions_and_after_separators() {
    for command in [
        "cd -- 'Source' && koolade_dependency cargo fetch --locked",
        "cd -- 'Source'&&koolade_dependency cargo fetch --locked",
        "FOO=bar koolade_dependency cargo fetch --locked",
        "koolade_dependency(cargo fetch --locked)",
        "cargo test --locked;  koolade_dependency cargo fetch --locked",
        "cargo test --locked\n koolade_dependency cargo fetch --locked",
        "cargo test --locked || koolade_dependency cargo fetch --locked",
    ] {
        assert!(
            validate_verification_commands(&[command.into()]).is_err(),
            "accepted broker command"
        );
    }
}

#[test]
fn rejects_unquoted_status_suffixes_and_malformed_quote_boundaries() {
    for command in [
        "cargo test --locked —passed",
        "cargo test --locked — passed: 3 synthetic tests",
        "cargo test --locked - passed: 3 synthetic tests",
        "cargo test --locked - failed",
        "cargo test --locked -failed",
        "cargo test 'unterminated",
        "cargo test \"unterminated",
        "# passed",
    ] {
        assert!(
            validate_verification_commands(&[command.into()]).is_err(),
            "accepted malformed report command"
        );
    }
}

#[test]
fn keeps_quoted_literals_scoped_commands_and_finite_multiline_commands() {
    for command in [
        "cd -- 'Source — koolade_dependency passed' && cargo test --locked",
        "printf -- 'koolade_dependency —passed'",
        "cargo test -- --passed",
        "cd -- 'Source App' && cargo test --locked\ncargo fmt --check",
    ] {
        assert!(
            validate_verification_commands(&[command.into()]).is_ok(),
            "rejected valid quoted or scoped command"
        );
    }
}
