use super::*;
use crate::execution::{
    contract::{
        DependencyCacheEcosystemV1, DependencyCacheRefV1, ExecutionEventKindV1, ExecutionEventV1,
        ExecutionModeV1, ExecutionRequestV1, ExecutionTarget, ResourceBudgetV1, WorkspaceRef,
    },
    docker::sandbox::WorkspaceSnapshot,
    policy::ExecutionPolicyV1,
};
use crate::persistence::execution_records::{
    ExecutionWorkspaceEntryKindV1, ExecutionWorkspaceEntryV1,
};
use std::collections::BTreeSet;

const ROOT_MANIFEST: &str =
    "[package]\nname = \"fixture-root\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

fn request(command: &str) -> ExecutionRequestV1 {
    let project_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let task_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let budget = ResourceBudgetV1::default();
    ExecutionRequestV1 {
        schema_version: 1,
        execution_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        authorization_generation: uuid::Uuid::new_v4().hyphenated().to_string(),
        project_id: project_id.clone(),
        task_id: task_id.clone(),
        target: ExecutionTarget::local(),
        controller_target_id: None,
        private_files_attached: false,
        workspace: WorkspaceRef {
            project_id: project_id.clone(),
            task_id: task_id.clone(),
            source_sha: "a".repeat(40),
        },
        destination_sha: None,
        mode: ExecutionModeV1::Implementation,
        image_digest: format!("sha256:{}", "b".repeat(64)),
        argv: vec!["sh".into(), "-s".into()],
        working_directory_relative: ".".into(),
        stdin: Some(command.into()),
        environment_allowlist: BTreeSet::new(),
        resource_budget: budget.clone(),
        deadline_unix_ms: 100_000,
        allowed_service_ports: BTreeSet::new(),
        broker_capability_ids: BTreeSet::new(),
        dependency_cache_refs: vec![DependencyCacheRefV1 {
            ecosystem: DependencyCacheEcosystemV1::Cargo,
            task_id,
            project_id,
            resolved_integrity: "locked-fixture".into(),
            target_arch: "amd64".into(),
            target_id: "local".into(),
            manifest_sha256: "c".repeat(64),
            size_bytes: 1,
        }],
        cancellation_generation: 1,
        request_sequence: 1,
        policy: ExecutionPolicyV1::for_mode(
            ExecutionModeV1::Implementation,
            budget,
            BTreeSet::new(),
        )
        .unwrap()
        .without_scoped_workspace_write(),
    }
}

fn snapshot() -> WorkspaceSnapshot {
    use sha2::{Digest, Sha256};
    let manifest_digest = format!("{:x}", Sha256::digest(ROOT_MANIFEST.as_bytes()));
    let source = "pub fn fixture() {}";
    let source_digest = format!("{:x}", Sha256::digest(source.as_bytes()));
    let records = [
        ("Cargo.toml", ROOT_MANIFEST, manifest_digest),
        ("src/lib.rs", source, source_digest),
    ]
    .into_iter()
    .map(|(path, contents, sha256)| ExecutionWorkspaceEntryV1 {
        relative_path: path.into(),
        kind: ExecutionWorkspaceEntryKindV1::File,
        sha256: Some(sha256),
        size_bytes: contents.len() as u64,
        mode: 0o644,
    })
    .collect::<Vec<_>>();
    let mut snapshot = WorkspaceSnapshot::from_record_entries(&records, None).unwrap();
    let mut archive = tar::Builder::new(Vec::new());
    for (path, contents) in [("Cargo.toml", ROOT_MANIFEST), ("src/lib.rs", source)] {
        let mut header = tar::Header::new_gnu();
        header.set_size(contents.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        archive
            .append_data(&mut header, path, contents.as_bytes())
            .unwrap();
    }
    snapshot.archive = archive.into_inner().unwrap();
    snapshot
}

#[test]
fn recovered_workspace_snapshot_without_git_provenance_cannot_reuse_artifacts() {
    let request = request("cargo test --locked --offline --lib focused_fixture");
    let recovered = snapshot();
    assert!(recovered.cache_provenance_missing());
    let key = super::super::key::CargoArtifactKeyV1::for_request(&request, &recovered);

    assert!(key.is_none());
    assert!(
        super::super::key::CargoArtifactKeyV1::for_request(&request, &recovered.runtime_copy())
            .is_none()
    );
}

fn events(stderr: &str, stdout: &str) -> Vec<ExecutionEventV1> {
    [
        (
            ExecutionEventKindV1::Stderr {
                chunk: stderr.into(),
            },
            1,
        ),
        (
            ExecutionEventKindV1::Stdout {
                chunk: stdout.into(),
            },
            2,
        ),
    ]
    .into_iter()
    .map(|(event, sequence)| ExecutionEventV1 {
        schema_version: 1,
        execution_id: "synthetic".into(),
        sequence,
        timestamp_unix_ms: 1,
        event,
    })
    .collect()
}

fn compiler_output(target: &str) -> String {
    format!(
        "error[E0631]: type mismatch in function arguments\n --> src/lib.rs:8:5\nerror: aborting due to 1 previous error\nerror: could not compile `fixture-root` ({target}) due to 1 previous error\n"
    )
}

#[test]
fn failed_pinned_nextest_summary_is_required_for_verification_dependency_publication() {
    let mut request = request("cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast");
    request.mode = ExecutionModeV1::Verification;
    request.stdin = Some("cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast".into());
    request.resource_budget = crate::execution::contract::ResourceBudgetV1::default();
    request.policy = ExecutionPolicyV1::for_mode(
        ExecutionModeV1::Verification,
        request.resource_budget.clone(),
        BTreeSet::new(),
    )
    .unwrap()
    .without_scoped_workspace_write();
    request.validate_at(1).unwrap();
    request.policy.validate_request(&request).unwrap();

    let failed = "     Summary [ 386.127s] 4000 tests run: 3999 passed, 1 failed, 36 skipped";
    assert!(failed_nextest_can_publish_dependencies(
        &request,
        &events(failed, "")
    ));
    assert!(!failed_command_can_publish_dependencies(
        &request,
        None,
        &events(failed, "")
    ));
    assert!(!failed_nextest_can_publish_dependencies(
        &request,
        &events("Summary [1.234s] 12 tests run: 12 passed, 0 failed", "")
    ));
    assert!(!failed_nextest_can_publish_dependencies(
        &request,
        &events("", failed)
    ));
    assert!(!failed_nextest_can_publish_dependencies(
        &request,
        &events(
            "     Summary [ 386.127s] 4000 tests run: 3999 passed, 1x failed, 36 skipped",
            ""
        )
    ));
    assert!(!failed_nextest_can_publish_dependencies(
        &request,
        &events("error: could not compile `fixture-root` (lib test)", "")
    ));

    let mut wrapped = request.clone();
    wrapped.argv = vec!["sh".into(), "-c".into()];
    assert!(!failed_nextest_can_publish_dependencies(
        &wrapped,
        &events(failed, "")
    ));
    let mut wrong_mode = request.clone();
    wrong_mode.mode = ExecutionModeV1::Implementation;
    assert!(!failed_nextest_can_publish_dependencies(
        &wrong_mode,
        &events(failed, "")
    ));
    assert!(!failed_command_can_publish_dependencies(
        &wrong_mode,
        None,
        &events(failed, "")
    ));
    let mut invalid_refs = request.clone();
    invalid_refs.dependency_cache_refs[0].task_id = "different-task".into();
    assert!(!failed_nextest_can_publish_dependencies(
        &invalid_refs,
        &events(failed, "")
    ));
}

#[test]
fn eligible_compiler_failures_publish_for_exact_check_and_focused_lib_test() {
    let snapshot = snapshot();
    let check = request("cargo check --locked --offline --tests");
    let package_name = root_package_name(&check, &snapshot);
    assert!(failed_command_can_publish_dependencies(
        &check,
        package_name.as_deref(),
        &events(
            &compiler_output("lib test"),
            "Checking fixture-root v0.1.0\n"
        ),
    ));

    let focused = request("cargo test --locked --offline --lib focused_fixture");
    assert!(failed_command_can_publish_dependencies(
        &focused,
        package_name.as_deref(),
        &events(
            &compiler_output("lib test"),
            "Compiling fixture-root v0.1.0\n"
        ),
    ));
    assert!(failed_command_can_publish_dependencies(
        &focused,
        package_name.as_deref(),
        &events(
            "",
            "test focused_fixture ... FAILED\ntest result: FAILED. 1 failed\n"
        ),
    ));
}

#[test]
fn root_only_compilation_is_required_to_reuse_existing_dependencies() {
    assert!(compiled_only_root_package(
        &events("Compiling fixture-root v0.1.0\n", ""),
        "fixture-root"
    ));
    assert!(!compiled_only_root_package(
        &events(
            "Compiling fixture-root v0.1.0\nCompiling dependency v1.0.0\n",
            ""
        ),
        "fixture-root"
    ));
    assert!(!compiled_only_root_package(
        &events("Compiling fixture-root v0.1.0\n", ""),
        "fixture-root-other"
    ));
    assert!(!compiled_only_root_package(
        &events("", "Compiling fixture-root v0.1.0\n"),
        "fixture-root"
    ));
    assert!(!compiled_only_root_package(
        &events("", "Checking fixture-root v0.1.0\n"),
        "fixture-root"
    ));
}

#[test]
fn compiler_failure_evidence_must_be_stderr_and_match_root_manifest_and_target() {
    let snapshot = snapshot();
    let check = request("cargo check --locked --offline --tests");
    let package_name = root_package_name(&check, &snapshot);
    assert!(!failed_command_can_publish_dependencies(
        &check,
        package_name.as_deref(),
        &events("", &compiler_output("lib test")),
    ));
    assert!(!failed_command_can_publish_dependencies(
        &check,
        package_name.as_deref(),
        &events(
            &compiler_output("lib test").replace("fixture-root", "dependency-name"),
            "",
        ),
    ));
    assert!(!failed_command_can_publish_dependencies(
        &check,
        package_name.as_deref(),
        &events(
            &compiler_output("build script"),
            "Checking fixture-root v0.1.0\n",
        ),
    ));

    let mut no_cargo_ref = check;
    no_cargo_ref.dependency_cache_refs.clear();
    assert!(!failed_command_can_publish_dependencies(
        &no_cargo_ref,
        package_name.as_deref(),
        &events(&compiler_output("lib test"), ""),
    ));
}

#[test]
fn bounded_commands_and_failure_summaries_stay_narrow() {
    assert!(is_focused_cargo_test_script(
        "cargo +1.98.1 test --locked --offline --lib focused_test"
    ));
    assert!(!is_focused_cargo_test_script(
        "cargo test --locked --lib focused; touch /tmp/x"
    ));
    assert!(is_locked_offline_workspace_check_script(
        "cargo check --locked --offline --tests"
    ));
    for output in [
        "error[E0432]: unresolved import\n --> /root/.cargo/registry/src/dep/src/lib.rs:1:1\nerror: could not compile `dependency-name` (lib) due to 1 previous error\n",
        "error[E0631]: local mismatch\n --> src/lib.rs:8:5\nerror: could not compile `dependency-name` (lib) due to 1 previous error\n",
        "error[E0631]: local mismatch\n --> src/lib.rs:8:5\nerror: could not compile `fixture-root` (build script) due to 1 previous error\n",
        "error[E0631]: local mismatch\n --> src/lib.rs:8:5\nerror: could not compile `fixture-root` (lib) due to 1 previous error\nNo space left on device\n",
        "error[E0631]: local mismatch\n --> src/lib.rs:8:5\nerror: could not compile `fixture-root` (lib) due to 1 previous error\nsignal: 9 (SIGKILL)\n",
        "error[E0432]: unresolved import\n --> /root/.cargo/registry/src/dep/src/lib.rs:1:1\nwarning: local warning\n --> src/lib.rs:8:5\nerror: could not compile `fixture-root` (lib) due to 1 previous error\n",
        "error[E0631]: local mismatch\n --> src/lib.rs:line:column\nerror: could not compile `fixture-root` (lib) due to 1 previous error\n",
    ] {
        assert!(!has_workspace_compiler_error(
            &events(output, ""),
            "fixture-root"
        ));
    }
}
