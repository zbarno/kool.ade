use super::{
    LocalRustBuildResources, bounded_swap_bytes, disk_bytes_from_value, resources_for_request,
    resources_from_value, swap_bytes_from_value, verification_swap_bytes,
};
use crate::execution::{
    contract::{ExecutionModeV1, ResourceBudgetV1},
    errors::ExecutionError,
};

#[test]
fn local_rust_build_budget_applies_only_to_exact_unoverridden_shell_request() {
    let default = ResourceBudgetV1::default();
    let opted_in_budget = ResourceBudgetV1 {
        memory_bytes: 8192 * 1024 * 1024,
        ..ResourceBudgetV1::default()
    };
    let opted_in = LocalRustBuildResources {
        budget: opted_in_budget.clone(),
        verification_swap_bytes: None,
        lib_test_swap_bytes: None,
    };
    let argv = vec!["sh".to_owned(), "-s".to_owned()];
    let exact_build = "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=1; /bin/sh -c 'cargo test --locked --offline --lib issue_source'";
    let exact_nextest = "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=1; /bin/sh -c 'cargo nextest run --locked --offline --lib issue_intake'";

    assert_eq!(
        resources_for_request(
            &default,
            Some(&opted_in),
            &argv,
            Some(exact_build),
            ExecutionModeV1::Implementation,
            true
        ),
        &opted_in_budget
    );
    assert_eq!(
        resources_for_request(
            &default,
            Some(&opted_in),
            &argv,
            Some(exact_nextest),
            ExecutionModeV1::Implementation,
            true
        ),
        &opted_in_budget
    );
    assert_eq!(
        resources_for_request(
            &default,
            None,
            &argv,
            Some(exact_build),
            ExecutionModeV1::Implementation,
            true
        ),
        &default
    );
    assert_eq!(
        resources_for_request(
            &default,
            Some(&opted_in),
            &argv,
            Some("git status"),
            ExecutionModeV1::Implementation,
            true,
        ),
        &default
    );
    assert_eq!(
        resources_for_request(
            &default,
            Some(&opted_in),
            &argv,
            Some(exact_build),
            ExecutionModeV1::Implementation,
            false
        ),
        &default
    );
    for argv in [
        vec!["/bin/sh".to_owned(), "-s".to_owned()],
        vec!["sh".to_owned(), "-c".to_owned()],
        vec!["cargo".to_owned(), "test".to_owned()],
    ] {
        assert_eq!(
            resources_for_request(
                &default,
                Some(&opted_in),
                &argv,
                Some(exact_build),
                ExecutionModeV1::Implementation,
                true
            ),
            &default
        );
    }
}

#[test]
fn local_rust_build_budget_applies_to_exact_raw_implementation_clippy() {
    let default = ResourceBudgetV1::default();
    let opted_in_budget = ResourceBudgetV1 {
        memory_bytes: 8192 * 1024 * 1024,
        ..default.clone()
    };
    let opted_in = LocalRustBuildResources {
        budget: opted_in_budget.clone(),
        verification_swap_bytes: None,
        lib_test_swap_bytes: None,
    };
    let argv = vec!["sh".to_owned(), "-s".to_owned()];
    let command = "cargo +1.98.1 clippy --locked --offline --all-targets -- -D warnings";

    assert_eq!(
        resources_for_request(
            &default,
            Some(&opted_in),
            &argv,
            Some(command),
            ExecutionModeV1::Implementation,
            true
        ),
        &opted_in_budget
    );
}

#[test]
fn local_rust_build_budget_applies_to_existing_and_exact_report_verification_commands() {
    let default = ResourceBudgetV1::default();
    let opted_in_budget = ResourceBudgetV1 {
        memory_bytes: 8192 * 1024 * 1024,
        temporary_disk_bytes: 8192 * 1024 * 1024,
        ..default.clone()
    };
    let opted_in = LocalRustBuildResources {
        budget: opted_in_budget.clone(),
        verification_swap_bytes: Some(1024 * 1024 * 1024),
        lib_test_swap_bytes: None,
    };
    let argv = vec!["sh".into(), "-s".into()];
    for command in [
        "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast",
        "cargo +1.98.1 test --locked --doc",
        "cargo +1.98.1 clippy --locked --all-targets -- -D warnings",
        "cargo check --locked --offline --tests",
        "cargo +1.98.1 check --locked --offline --tests",
        "cargo test --locked --offline --lib module::case_9",
        "cargo +1.98.1 test --locked --offline --lib module::case_9",
    ] {
        assert_eq!(
            resources_for_request(
                &default,
                Some(&opted_in),
                &argv,
                Some(command),
                ExecutionModeV1::Verification,
                true
            ),
            &opted_in_budget
        );
        assert_eq!(
            resources_for_request(
                &default,
                None,
                &argv,
                Some(command),
                ExecutionModeV1::Verification,
                true
            ),
            &default,
            "unset opt-in changed resources for {command}"
        );
    }
    for command in [
        "cargo test --locked --doc",
        "cargo +1.98.1 test --locked --all-targets",
        "cargo +1.98.1 test --locked --doc && echo done",
        "cargo check --locked --offline --tests --all-targets",
        "cargo test --locked --offline --lib --ignored",
        "cargo test --locked --offline --lib first second",
        "cargo test --locked --offline --lib module::bad-filter",
    ] {
        assert_eq!(
            resources_for_request(
                &default,
                Some(&opted_in),
                &argv,
                Some(command),
                ExecutionModeV1::Verification,
                true
            ),
            &default
        );
    }
    assert_eq!(
        resources_for_request(
            &default,
            Some(&opted_in),
            &argv,
            Some("cargo +1.98.1 test --locked --doc"),
            ExecutionModeV1::Implementation,
            true
        ),
        &default
    );
}

#[test]
fn local_rust_build_setting_accepts_only_bounded_ascii_decimal_values() {
    let resources = resources_from_value(Some("8192")).unwrap().unwrap();
    assert_eq!(resources.memory_bytes, 8192 * 1024 * 1024);
    assert!(resources_from_value(None).unwrap().is_none());
    let upper_bound = resources_from_value(Some("12288")).unwrap().unwrap();
    assert_eq!(upper_bound.memory_bytes, 12288 * 1024 * 1024);
    for invalid in ["", "4095", "12289", "4GiB", " 4096", "+4096", "٤٠٩٦"] {
        let result: Result<Option<ResourceBudgetV1>, ExecutionError> =
            resources_from_value(Some(invalid));
        assert!(result.is_err(), "accepted {invalid:?}");
    }
}

#[test]
fn local_rust_build_disk_setting_accepts_only_bounded_ascii_decimal_values() {
    assert_eq!(
        disk_bytes_from_value(Some("4096")).unwrap(),
        4096 * 1024 * 1024
    );
    assert_eq!(
        disk_bytes_from_value(Some("8192")).unwrap(),
        8192 * 1024 * 1024
    );
    for invalid in ["", "4095", "8193", "4GiB", " 4096", "+4096", "٤٠٩٦"] {
        assert!(
            disk_bytes_from_value(Some(invalid)).is_err(),
            "accepted {invalid:?}"
        );
    }
}

#[test]
fn local_verification_swap_is_bounded_by_total_ram_and_swap() {
    assert_eq!(swap_bytes_from_value(Some("1")).unwrap(), 1024 * 1024);
    assert_eq!(
        swap_bytes_from_value(Some("4096")).unwrap(),
        4096 * 1024 * 1024
    );
    assert_eq!(
        verification_swap_bytes(8192 * 1024 * 1024, Some("4096")).unwrap(),
        4096 * 1024 * 1024
    );
    for invalid in [
        "",
        "0",
        "4097",
        "999999999999999999999",
        "1.5",
        " 1",
        "+1",
        "١",
    ] {
        assert!(
            swap_bytes_from_value(Some(invalid)).is_err(),
            "accepted {invalid:?}"
        );
    }
    assert!(swap_bytes_from_value(None).is_err());
    assert!(verification_swap_bytes(8193 * 1024 * 1024, Some("4096")).is_err());
    assert!(verification_swap_bytes(u64::MAX, Some("1")).is_err());
}

#[test]
fn local_lib_test_swap_is_explicit_and_bounded_by_total_ram_and_swap() {
    assert_eq!(
        bounded_swap_bytes(
            8192 * 1024 * 1024,
            "KOOLADE_LOCAL_RUST_LIB_TEST_SWAP_MIB",
            Some("4096")
        )
        .unwrap(),
        4096 * 1024 * 1024
    );
    for invalid in ["0", "4097", "x", " 4", "4.0"] {
        assert!(
            bounded_swap_bytes(
                8192 * 1024 * 1024,
                "KOOLADE_LOCAL_RUST_LIB_TEST_SWAP_MIB",
                Some(invalid)
            )
            .is_err()
        );
    }
    assert!(
        bounded_swap_bytes(
            8193 * 1024 * 1024,
            "KOOLADE_LOCAL_RUST_LIB_TEST_SWAP_MIB",
            Some("4096")
        )
        .is_err()
    );
    assert!(
        bounded_swap_bytes(
            8192 * 1024 * 1024,
            "KOOLADE_LOCAL_RUST_LIB_TEST_SWAP_MIB",
            Some("4097")
        )
        .is_err()
    );
}
