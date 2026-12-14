use super::super::cargo_template as template;
use super::*;

#[test]
// Production boundary: generated Cargo argv crosses the ExecutionRequest
// validator before an approved recipe can reach execution; a validator-only
// test cannot prove the template's actual arguments satisfy that contract.
// This uses synthetic IDs and in-process policy validation only, with no
// Docker, SSH, network, or credentials; setup cost is low.
fn filled_cargo_commands_validate_while_standalone_absolute_paths_remain_rejected() {
    use crate::execution::{
        contract::{ExecutionModeV1, ExecutionRequestV1, ResourceBudgetV1, WorkspaceRef},
        policy::ExecutionPolicyV1,
    };
    use std::collections::BTreeSet;

    let mut draft = Draft::default();
    template::fill(&mut draft, "fixture_app", Some("ui::opens_window"));
    let budget = ResourceBudgetV1 {
        cpu_millis: 2_000,
        memory_bytes: 1024 * 1024 * 1024,
        process_count: 32,
        temporary_disk_bytes: 1024 * 1024 * 1024,
        output_bytes: 8 * 1024 * 1024,
    };
    for argv_lines in [&draft.build.argv_lines, &draft.test.argv_lines] {
        let argv = std::iter::once("cargo".to_owned())
            .chain(argv_lines.lines().map(str::to_owned))
            .collect::<Vec<_>>();
        let ids = (0..4)
            .map(|_| uuid::Uuid::new_v4().hyphenated().to_string())
            .collect::<Vec<_>>();
        let policy = ExecutionPolicyV1::for_approved_recipe(
            budget.clone(),
            ".".into(),
            "user-approval:fixture".into(),
            "cargo".into(),
            argv[1..].to_vec(),
            ".".into(),
            BTreeSet::new(),
        )
        .unwrap();
        let request = ExecutionRequestV1 {
            schema_version: 1,
            execution_id: ids[0].clone(),
            authorization_generation: ids[1].clone(),
            project_id: ids[2].clone(),
            task_id: ids[3].clone(),
            target: crate::execution::contract::ExecutionTarget::local(),
            controller_target_id: None,
            private_files_attached: false,
            workspace: WorkspaceRef {
                project_id: ids[2].clone(),
                task_id: ids[3].clone(),
                source_sha: "a".repeat(40),
            },
            destination_sha: None,
            mode: ExecutionModeV1::Verification,
            image_digest: format!("sha256:{}", "b".repeat(64)),
            argv: argv.clone(),
            working_directory_relative: ".".into(),
            stdin: None,
            environment_allowlist: BTreeSet::new(),
            resource_budget: budget.clone(),
            deadline_unix_ms: 60_000,
            allowed_service_ports: BTreeSet::new(),
            broker_capability_ids: BTreeSet::from([uuid::Uuid::new_v4().hyphenated().to_string()]),
            dependency_cache_refs: Vec::new(),
            cancellation_generation: 1,
            request_sequence: 1,
            policy,
        };
        assert!(request.validate_at(1).is_ok(), "{argv:?}");

        let mut rejected = request;
        rejected
            .argv
            .push("/run/koolade-runtime-qa/cargo-test".into());
        rejected.policy = ExecutionPolicyV1::for_approved_recipe(
            budget.clone(),
            ".".into(),
            "user-approval:fixture".into(),
            "cargo".into(),
            rejected.argv[1..].to_vec(),
            ".".into(),
            BTreeSet::new(),
        )
        .unwrap();
        assert!(rejected.validate_at(1).is_err());
    }
}

#[test]
fn cargo_test_filter_accepts_names_and_rejects_options_or_shell_syntax() {
    assert!(template::valid_test_filter("module::test_name"));
    for filter in ["", "--ignored", "module;echo", "test name", "module::"] {
        assert!(!template::valid_test_filter(filter), "{filter:?}");
    }
    let mut draft = Draft::default();
    template::fill(&mut draft, "fixture_app", Some("module::test_name"));
    let args = draft.test.argv_lines.lines().collect::<Vec<_>>();
    let lib = args
        .iter()
        .position(|argument| *argument == "--lib")
        .unwrap();
    assert_eq!(args[lib + 1], "module::test_name");
}
