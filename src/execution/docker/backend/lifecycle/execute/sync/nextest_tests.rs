use super::{nextest_report_eligible, retain_nextest_report_after_timeout};
use crate::execution::{
    contract::{
        DependencyCacheEcosystemV1, DependencyCacheRefV1, ExecutionModeV1, ExecutionRequestV1,
        ExecutionTarget, ResourceBudgetV1, WorkspaceRef,
    },
    policy::ExecutionPolicyV1,
};
use std::collections::BTreeSet;

const SCRIPT: &str = "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast";

fn request() -> ExecutionRequestV1 {
    let budget = ResourceBudgetV1::default();
    ExecutionRequestV1 {
        schema_version: 1,
        execution_id: "6e1a2f67-8203-45e4-a6aa-f0ed30ceec9f".into(),
        authorization_generation: "6e1a2f67-8203-45e4-a6aa-f0ed30ceec9f".into(),
        project_id: "74a2c02f-54cb-4b31-8e1b-788b8bafc46f".into(),
        task_id: "6ebba11a-1e10-45c0-a7e1-ea7194c58b23".into(),
        target: ExecutionTarget::local(),
        controller_target_id: None,
        private_files_attached: false,
        workspace: WorkspaceRef {
            project_id: "74a2c02f-54cb-4b31-8e1b-788b8bafc46f".into(),
            task_id: "6ebba11a-1e10-45c0-a7e1-ea7194c58b23".into(),
            source_sha: "a".repeat(40),
        },
        destination_sha: None,
        mode: ExecutionModeV1::Verification,
        image_digest: format!("sha256:{}", "b".repeat(64)),
        argv: vec!["sh".into(), "-s".into()],
        working_directory_relative: ".".into(),
        stdin: Some(SCRIPT.into()),
        environment_allowlist: BTreeSet::new(),
        resource_budget: budget.clone(),
        deadline_unix_ms: 100_000,
        allowed_service_ports: BTreeSet::new(),
        broker_capability_ids: BTreeSet::new(),
        dependency_cache_refs: vec![DependencyCacheRefV1 {
            ecosystem: DependencyCacheEcosystemV1::Cargo,
            task_id: "6ebba11a-1e10-45c0-a7e1-ea7194c58b23".into(),
            project_id: "74a2c02f-54cb-4b31-8e1b-788b8bafc46f".into(),
            resolved_integrity: "cargo-lock:fixture-integrity".into(),
            target_arch: "x86_64".into(),
            target_id: "local".into(),
            manifest_sha256: "c".repeat(64),
            size_bytes: 1024,
        }],
        cancellation_generation: 1,
        request_sequence: 1,
        policy: ExecutionPolicyV1::for_mode(ExecutionModeV1::Verification, budget, BTreeSet::new())
            .unwrap()
            .without_scoped_workspace_write(),
    }
}

fn approved_recipe_policy() -> ExecutionPolicyV1 {
    ExecutionPolicyV1::for_approved_recipe(
        ResourceBudgetV1::default(),
        "crates/demo".into(),
        "user-approval:nextest-test".into(),
        "cargo".into(),
        vec!["nextest".into(), "run".into()],
        "crates/demo".into(),
        BTreeSet::new(),
    )
    .unwrap()
}

fn apply_valid_recipe(request: &mut ExecutionRequestV1, policy: ExecutionPolicyV1) {
    request.argv = vec!["cargo".into(), "nextest".into(), "run".into()];
    request.stdin = None;
    request.working_directory_relative = "crates/demo".into();
    request.policy = policy;
    request.validate_at(1).unwrap();
}

#[test]
fn exact_app_owned_nextest_request_is_eligible() {
    let candidate = request();
    candidate.validate_at(1).unwrap();
    assert_eq!(candidate.dependency_cache_refs.len(), 1);
    assert!(nextest_report_eligible(&candidate, true));
    assert!(!nextest_report_eligible(&request(), false));
}

#[test]
fn nextest_report_eligibility_rejects_command_and_authority_suffixes() {
    let mut candidate = request();
    candidate.argv.push("; touch /tmp/untrusted".into());
    assert!(!nextest_report_eligible(&candidate, true));

    let mut candidate = request();
    candidate.stdin = Some(format!("{SCRIPT}\necho extra"));
    assert!(!nextest_report_eligible(&candidate, true));

    let mut candidate = request();
    candidate.controller_target_id = Some("local".into());
    assert!(!nextest_report_eligible(&candidate, true));

    let mut candidate = request();
    candidate.mode = ExecutionModeV1::Implementation;
    assert!(!nextest_report_eligible(&candidate, true));

    let mut candidate = request();
    candidate.target = ExecutionTarget::remote("a7cc40f5-57a8-4169-85b6-933c54d5e902");
    assert!(!nextest_report_eligible(&candidate, true));
}

#[test]
fn nextest_report_eligibility_rejects_unbounded_or_scoped_authority() {
    let mut candidate = request();
    candidate.resource_budget.cpu_millis = 0;
    assert!(!nextest_report_eligible(&candidate, true));

    let mut candidate = request();
    candidate.allowed_service_ports.insert(8080);
    assert!(!nextest_report_eligible(&candidate, true));

    let mut candidate = request();
    candidate
        .broker_capability_ids
        .insert("6e1a2f67-8203-45e4-a6aa-f0ed30ceec9f".into());
    assert!(!nextest_report_eligible(&candidate, true));

    let mut candidate = request();
    candidate.private_files_attached = true;
    assert!(!nextest_report_eligible(&candidate, true));

    let mut candidate = request();
    candidate.policy = candidate
        .policy
        .clone()
        .without_scoped_workspace_write()
        .with_artifact_paths(vec!["evidence/report.xml".into()])
        .unwrap();
    assert!(!nextest_report_eligible(&candidate, true));

    let mut candidate = request();
    let policy = approved_recipe_policy()
        .with_source_output_paths(vec![
            "crates/demo/target/nextest/default/nextest.xml".into(),
        ])
        .unwrap();
    apply_valid_recipe(&mut candidate, policy);
    assert!(!nextest_report_eligible(&candidate, true));

    let mut candidate = request();
    let policy = approved_recipe_policy()
        .with_source_input_paths(vec!["crates/demo/private-input.txt".into()])
        .unwrap();
    apply_valid_recipe(&mut candidate, policy);
    assert!(!nextest_report_eligible(&candidate, true));

    let mut candidate = request();
    apply_valid_recipe(&mut candidate, approved_recipe_policy());
    assert!(!nextest_report_eligible(&candidate, true));
}

#[test]
fn timeout_stage_out_retains_reports_only_for_eligible_verification() {
    let candidate = request();

    assert!(retain_nextest_report_after_timeout(&candidate, true, true));
    assert!(!retain_nextest_report_after_timeout(
        &candidate, true, false
    ));
    assert!(!retain_nextest_report_after_timeout(
        &candidate, false, true
    ));

    let mut ineligible = candidate;
    ineligible.stdin = Some("cargo test".into());
    assert!(!retain_nextest_report_after_timeout(
        &ineligible,
        true,
        true
    ));
}
