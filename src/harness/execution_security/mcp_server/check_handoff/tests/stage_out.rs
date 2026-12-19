use super::*;

#[cfg(unix)]
#[test]
fn incidental_inspections_preserve_stage_out_marker_until_same_command_retries() {
    let buffer = Arc::new(Mutex::new(HandoffState::default()));
    let command = "cargo test --locked --offline --lib parser::accepts";
    use sha2::Digest as _;
    let expected: [u8; 32] = sha2::Sha256::digest(command.as_bytes()).into();

    record_stage_out_archive_outcome(&buffer, command, true);
    for inspection in ["git diff --stat", "cat README.md"] {
        record_stage_out_archive_outcome(&buffer, inspection, false);
        assert_eq!(
            buffer
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .stage_out_archive_command,
            Some(expected)
        );
    }

    record_stage_out_archive_outcome(&buffer, command, false);
    assert_eq!(
        buffer
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .stage_out_archive_command,
        None
    );
}

#[cfg(unix)]
#[test]
fn new_cargo_test_or_check_outcome_clears_stage_out_marker() {
    let buffer = Arc::new(Mutex::new(HandoffState::default()));
    let failed_command = "cargo test --locked --offline --lib parser::accepts";
    for command in [
        "cargo +1.98.1 check --locked --offline --tests",
        "cargo test --locked --offline --lib parser::another_test",
    ] {
        record_stage_out_archive_outcome(&buffer, failed_command, true);
        record_stage_out_archive_outcome(&buffer, command, false);
        assert_eq!(
            buffer
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .stage_out_archive_command,
            None
        );
    }
}
