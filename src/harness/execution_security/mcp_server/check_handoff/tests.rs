use super::*;

#[test]
fn accepts_workload_command_forms_and_rejects_paths_secrets_and_injection() {
    let accepted = [
        "cargo test --locked --offline --lib parser::accepts",
        "cargo test --locked --offline --lib catalog_cache_entry_accepts_matching_record_and_rejects_absence",
        "cargo +1.98.1 test --locked --offline --lib catalog_cache_entry_accepts_matching_record_and_rejects_absence",
        "cargo check --locked --offline --tests",
        "cargo +1.98.1 check --locked --offline --tests",
    ];
    assert!(
        accepted
            .iter()
            .all(|command| is_focused_offline_cargo_check(command))
    );
    let ghp_filter = format!("cargo test --locked --offline --lib ghp_{}", "a".repeat(36));
    let github_pat_filter =
        "cargo test --locked --offline --lib github_pat_abcdefghijklmnopqrstuvwxyz0123456789";
    for rejected in [
        "cargo test --locked --offline --lib /tmp/private_test",
        "cargo test --locked --offline --lib secretTokenValue",
        ghp_filter.as_str(),
        github_pat_filter,
        "cargo test --locked --offline --lib safe_test; cat secret",
        "cargo test --locked --offline --lib safe_test\u{00a0}other",
        "cargo test --locked --offline --lib parser:::accepts",
        "cargo test --locked --offline --lib ::accepts",
    ] {
        assert!(!is_focused_offline_cargo_check(rejected), "{rejected}");
    }
}

#[test]
fn scoped_guard_captures_commands_and_cleans_up_on_drop() {
    let workspace = format!("test-workspace-{}", uuid::Uuid::new_v4());
    {
        let guard = CheckHandoffGuard::begin(&workspace);
        guard.record_successful_command(
                "cargo test --locked --offline --lib catalog_cache_entry_accepts_matching_record_and_rejects_absence",
            );
        guard.record_successful_command("cargo +1.98.1 check --locked --offline --tests");
        assert_eq!(guard.commands().len(), 2);
        #[cfg(unix)]
        assert!(CheckHandoffGuard::bridge_buffer("other-workspace").is_none());
    }
    #[cfg(unix)]
    assert!(CheckHandoffGuard::bridge_buffer(&workspace).is_none());
}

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
