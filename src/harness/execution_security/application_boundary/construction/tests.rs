use super::assigned_access::{planner_local_resource_budget, requested_access};
use super::*;
use crate::{
    computer_use::{
        ComputerActionActorV1, ComputerIdentityV1,
        mcp::{
            COMPUTER_USE_MCP_VERSION_V1, ComputerUseCallerV1, ComputerUseMcpHostV1,
            ComputerUseMcpRequestV1, ComputerUseMcpResponseV1, ComputerUseMcpStatusV1,
        },
    },
    harness::{ComputerUseMcpAccessV1, ExecutionMode},
};
use std::sync::atomic::AtomicBool;

#[derive(Debug)]
struct ActiveClaim;

impl crate::execution::session::AuthorizationGenerationVerifier for ActiveClaim {
    fn generation(&self) -> String {
        "synthetic-claim-generation".into()
    }

    fn verify(&self, generation: &str) -> Result<(), crate::execution::errors::ExecutionError> {
        if generation == self.generation() {
            Ok(())
        } else {
            Err(crate::execution::errors::ExecutionError::new(
                crate::execution::errors::ExecutionErrorKind::PolicyDenied,
                "claim generation mismatch",
                false,
            ))
        }
    }
}

struct FixtureHost;

impl ComputerUseMcpHostV1 for FixtureHost {
    fn handle(
        &self,
        _: &ComputerUseCallerV1,
        _: ComputerUseMcpRequestV1,
        _: &AtomicBool,
    ) -> ComputerUseMcpResponseV1 {
        ComputerUseMcpResponseV1 {
            schema_version: COMPUTER_USE_MCP_VERSION_V1,
            status: ComputerUseMcpStatusV1::Denied,
            summary: "Denied".into(),
            reason_code: Some("denied".into()),
            session_id: None,
            capabilities: vec![],
            observation: None,
            action_outcome: None,
        }
    }
}

fn access(role_id: &str) -> anyhow::Result<ComputerUseMcpAccessV1> {
    ComputerUseMcpAccessV1::new(
        ComputerUseCallerV1 {
            identity: ComputerIdentityV1 {
                project_id: "00000000-0000-4000-8000-000000000001".into(),
                task_id: "00000000-0000-4000-8000-000000000002".into(),
                user_id: "00000000-0000-4000-8000-000000000003".into(),
                session_id: "00000000-0000-4000-8000-000000000004".into(),
            },
            actor: ComputerActionActorV1::Agent,
            role_id: role_id.into(),
        },
        std::sync::Arc::new(FixtureHost),
    )
}

#[test]
fn computer_use_grants_are_bound_to_an_eligible_mode_and_exact_role_manifest() {
    let implementer = access("implementer/v1").unwrap();
    assert!(
        validate_computer_use_invocation(
            &implementer,
            ExecutionMode::Planning,
            Some("00000000-0000-4000-8000-000000000002"),
            Some("implementer/v1"),
            None,
        )
        .is_err()
    );
    assert!(
        validate_computer_use_invocation(
            &implementer,
            ExecutionMode::Implementation,
            Some("00000000-0000-4000-8000-000000000002"),
            Some("repair/v1"),
            None,
        )
        .is_err()
    );
    assert!(access("manager/v9").is_err());
}

fn assigned_planning_request(
    mode: ExecutionMode,
    repo_root: std::path::PathBuf,
    task_id: Option<String>,
    execution_workspace: Option<crate::execution::contract::WorkspaceRef>,
) -> PlanningRequest {
    let (progress_tx, _progress_rx) = std::sync::mpsc::channel();
    PlanningRequest {
        investigation_authorization: None,
        mode,
        task_id,
        execution_workspace,
        destination_sha: None,
        authorization_verifier: None,
        prompt_manifest: None,
        reasoning_level: "off".into(),
        telemetry_phase: None,
        repo_root,
        runtime_config_source: None,
        prompt_body: "synthetic assigned task".into(),
        system_instructions: String::new(),
        timeout: std::time::Duration::from_secs(1),
        progress_tx,
        cancel: std::sync::Arc::new(AtomicBool::new(false)),
        review_identity: None,
        selected_reference: None,
        planner_reference_context: None,
        computer_use: None,
    }
}

fn assigned_workspace() -> crate::execution::contract::WorkspaceRef {
    crate::execution::contract::WorkspaceRef {
        project_id: "00000000-0000-4000-8000-000000000001".into(),
        task_id: "00000000-0000-4000-8000-000000000002".into(),
        source_sha: "a".repeat(40),
    }
}

fn planner_v8_manifest() -> crate::harness::prompt_catalog::PromptManifest {
    crate::harness::prompt_catalog::PromptManifest {
        role_version: "planner/v8".into(),
        system_template_sha256: String::new(),
        policy_template_sha256: String::new(),
        user_template_sha256: String::new(),
        output_schema_version: String::new(),
        privilege_profile:
            "assigned_task_workspace; bounded_repository_tools; propose_typed_actions_only".into(),
        confirmed_full_suite_gates: Vec::new(),
    }
}

// Production boundary: request classification chooses whether planning can
// use full app-mediated tools. The Docker session still validates and mounts
// the exact owned clone; this unit test verifies only policy selection and
// task/workspace binding. It needs no Docker or SSH and uses a temporary tree.
#[test]
fn assigned_planning_in_an_app_task_clone_gets_developer_tools() {
    let root = std::env::temp_dir().join(format!(
        "koolade-assigned-planning-{}",
        uuid::Uuid::new_v4()
    ));
    let projects = root.join("projects");
    let workspace_root = projects
        .join("sample-project-1234567890abcdef")
        .join("task-repositories")
        .join("root")
        .join("task-1234567890abcdef");
    std::fs::create_dir_all(workspace_root.join(".git")).unwrap();
    let workspace = assigned_workspace();
    let request = assigned_planning_request(
        ExecutionMode::Planning,
        workspace_root.clone(),
        Some(workspace.task_id.clone()),
        Some(workspace),
    );

    assert_eq!(
        requested_access(&request, &projects).unwrap(),
        ToolAccess::BoundedImplementation
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn planning_on_a_user_checkout_stays_read_only_and_mismatched_bindings_fail() {
    let root = std::env::temp_dir().join(format!(
        "koolade-assigned-planning-{}",
        uuid::Uuid::new_v4()
    ));
    let projects = root.join("projects");
    let checkout = root.join("user-checkout");
    std::fs::create_dir_all(checkout.join(".git")).unwrap();
    std::fs::create_dir_all(&projects).unwrap();
    let workspace = assigned_workspace();
    let request = assigned_planning_request(
        ExecutionMode::Planning,
        checkout.clone(),
        Some(workspace.task_id.clone()),
        Some(workspace.clone()),
    );
    assert_eq!(
        requested_access(&request, &projects).unwrap(),
        ToolAccess::ReadOnly
    );

    let mismatched = assigned_planning_request(
        ExecutionMode::Planning,
        checkout,
        Some("00000000-0000-4000-8000-000000000099".into()),
        Some(workspace),
    );
    assert!(requested_access(&mismatched, &projects).is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn planner_without_selected_reference_keeps_ordinary_scope() {
    // Production boundary: the default Planner request has no reference lease and is
    // accepted as ordinary scope. The MCP registry's absent-capability behavior is
    // covered by its route registration test. No external services; low setup cost.
    let request = assigned_planning_request(
        ExecutionMode::Planning,
        std::env::temp_dir(),
        Some("task-synthetic".into()),
        None,
    );
    assert!(selected_planner_reference(&request).unwrap().is_none());
}

#[test]
fn selected_planner_reference_rejects_same_task_different_feature_context() {
    // Production boundary: lease-to-app-context equality before tool construction.
    // This catches same-workspace cross-feature substitution; no external services.
    let binding = crate::artifacts::reference_selection::PlannerReferenceBinding {
        project_id: uuid::Uuid::new_v4(),
        workspace_id: "project:task:source".into(),
        task_id: "task-synthetic".into(),
        feature_uid: "feature-uid-a".into(),
        feature_id: "feature-a".into(),
        spec_revision: "spec-a".into(),
        plan_revision: Some("plan-a".into()),
    };
    let mut context = binding.clone();
    context.feature_uid = "feature-uid-b".into();
    context.feature_id = "feature-b".into();
    assert!(validate_planner_reference_binding(&binding, &context).is_err());
}

// Production boundary: Planner v8 keeps the existing app-owned implementation
// MCP surface while local execution gets a low resource budget. This tests
// request classification before session startup, so Docker/SSH are not needed;
// setup is one synthetic registered task clone.
#[test]
fn planner_v8_on_registered_app_clone_gets_local_budget_and_existing_tools() {
    let root =
        std::env::temp_dir().join(format!("koolade-planner-budget-{}", uuid::Uuid::new_v4()));
    let projects = root.join("projects");
    let checkout = projects
        .join("sample-project-1234567890abcdef")
        .join("task-repositories")
        .join("root")
        .join("task-1234567890abcdef");
    std::fs::create_dir_all(checkout.join(".git")).unwrap();
    let workspace = assigned_workspace();
    let mut request = assigned_planning_request(
        ExecutionMode::Planning,
        checkout.clone(),
        Some(workspace.task_id.clone()),
        Some(workspace),
    );
    request.prompt_manifest = Some(planner_v8_manifest());

    let base_budget = default_resource_budget(request.task_id.as_deref());
    let dedicated_budget = planner_local_resource_budget(&request, &projects, base_budget.clone());
    assert_eq!(dedicated_budget.cpu_millis, 1_000);
    assert_eq!(dedicated_budget.memory_bytes, 1024 * 1024 * 1024);
    assert!(request.authorization_verifier.is_none());
    let dedicated_access = requested_access(&request, &projects).unwrap();
    assert_eq!(dedicated_access, ToolAccess::BoundedImplementation);

    request.authorization_verifier = Some(std::sync::Arc::new(ActiveClaim));
    let budget = planner_local_resource_budget(&request, &projects, base_budget);
    assert_eq!(budget, dedicated_budget);
    assert!(request.authorization_verifier.is_some());
    assert_eq!(
        requested_access(&request, &projects).unwrap(),
        dedicated_access
    );

    let lower_budget = crate::execution::contract::ResourceBudgetV1 {
        cpu_millis: 750,
        memory_bytes: 512 * 1024 * 1024,
        ..default_resource_budget(request.task_id.as_deref())
    };
    assert_eq!(
        planner_local_resource_budget(&request, &projects, lower_budget.clone()),
        lower_budget
    );

    request.mode = ExecutionMode::TaskGeneration;
    assert_eq!(
        planner_local_resource_budget(
            &request,
            &projects,
            default_resource_budget(request.task_id.as_deref())
        ),
        default_resource_budget(request.task_id.as_deref())
    );
    request.mode = ExecutionMode::Planning;
    request.prompt_manifest.as_mut().unwrap().role_version = "planner/v7".into();
    assert_eq!(
        planner_local_resource_budget(
            &request,
            &projects,
            default_resource_budget(request.task_id.as_deref())
        ),
        default_resource_budget(request.task_id.as_deref())
    );
    request.prompt_manifest = Some(planner_v8_manifest());
    request.prompt_manifest.as_mut().unwrap().privilege_profile = "bounded_repository_tools".into();
    assert_eq!(
        planner_local_resource_budget(
            &request,
            &projects,
            default_resource_budget(request.task_id.as_deref())
        ),
        default_resource_budget(request.task_id.as_deref())
    );
    request.prompt_manifest = Some(planner_v8_manifest());
    request.execution_workspace = None;
    assert_eq!(
        planner_local_resource_budget(
            &request,
            &projects,
            default_resource_budget(request.task_id.as_deref())
        ),
        default_resource_budget(request.task_id.as_deref())
    );

    request.execution_workspace = Some(crate::execution::contract::WorkspaceRef {
        source_sha: "invalid".into(),
        ..assigned_workspace()
    });
    assert_eq!(
        planner_local_resource_budget(
            &request,
            &projects,
            default_resource_budget(request.task_id.as_deref())
        ),
        default_resource_budget(request.task_id.as_deref())
    );
    std::fs::remove_dir_all(root).unwrap();
}
