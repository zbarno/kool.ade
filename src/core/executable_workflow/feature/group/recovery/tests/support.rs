use super::*;
use crate::{artifacts::planning_store::StoreMode, persistence::telemetry::record::WorkflowChild};
use std::num::NonZeroU32;

mod lifecycle_fixture;

pub struct WorkflowFixture {
    pub _temporary: tempfile::TempDir,
    pub store: PlanningStore,
    pub key: DefinitionKey,
    pub definition: StoredDefinition,
    pub scope: WorkflowChild,
}

pub fn workflow() -> WorkflowFixture {
    let temporary = tempfile::tempdir().unwrap();
    let store = PlanningStore::new(Uuid::new_v4(), temporary.path(), StoreMode::ManagedLocal);
    let key = DefinitionKey {
        task_intent: Uuid::new_v4(),
        phase: SourceFile::Implementation,
        version: NonZeroU32::MIN,
    };
    StoredDefinition::create(
        &store,
        key,
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/executable-workflow/feature-implementation.py"
        )),
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/executable-workflow/feature-implementation.json"
        )),
    )
    .unwrap();
    let definition = StoredDefinition::load(&store, key).unwrap();
    let scope = WorkflowChild {
        project: store.project_id,
        definition: key,
        execution: Uuid::new_v4(),
        group: "implement_children".into(),
        child: Uuid::new_v4(),
        planning_uid: Some(Uuid::new_v4().to_string()),
        attempt: Uuid::new_v4(),
    };
    assert_ne!(
        scope.child.to_string(),
        scope.planning_uid.as_deref().unwrap(),
        "planning and lifecycle identities must stay distinct in recovery fixtures"
    );
    lifecycle_fixture::persist_task(
        &store,
        &scope.child.to_string(),
        scope.planning_uid.as_deref().unwrap(),
    );
    let journal = WorkflowJournal::open(&store, key, scope.execution).unwrap();
    let digest = "a".repeat(64);
    use Transition::*;
    let transitions = [
        Activated,
        Started {
            node: "prepare_workspace".into(),
        },
        WorkspacePrepared {
            node: "prepare_workspace".into(),
            digest: digest.clone(),
        },
        Traversed {
            edge: "prepare_workspace.decompose".into(),
        },
        Started {
            node: "decompose".into(),
        },
        TaskGraphProduced {
            node: "decompose".into(),
            digest: digest.clone(),
        },
        Traversed {
            edge: "decompose.implement_children".into(),
        },
        Started {
            node: scope.group.clone(),
        },
        TaskGroupExpanded {
            node: scope.group.clone(),
            digest,
        },
        ChildStarted {
            node: scope.group.clone(),
            task: scope.child,
            attempt: scope.attempt,
        },
        ChildFinished {
            node: scope.group.clone(),
            task: scope.child,
            attempt: scope.attempt,
            verified_head: None,
        },
    ];
    for (index, transition) in transitions.into_iter().enumerate() {
        journal
            .append(ObservedEvent {
                schema_version: 1,
                execution: scope.execution,
                graph_digest: definition.graph.digest().into(),
                sequence: index as u64 + 1,
                observed_at: chrono::Utc::now(),
                transition,
            })
            .unwrap();
    }
    drop(journal);
    WorkflowFixture {
        _temporary: temporary,
        store,
        key,
        definition,
        scope,
    }
}

pub fn pre_command_proof(
    handle: &crate::execution::backend::ExecutionHandleV1,
    generation: &str,
    workspace: &crate::execution::contract::WorkspaceRef,
) -> crate::execution::remote::protocol::PreCommandFailureProofV1 {
    pre_command_proof_with_lifecycle(
        handle,
        generation,
        workspace,
        &[
            crate::execution::contract::ExecutionLifecycleV1::Queued,
            crate::execution::contract::ExecutionLifecycleV1::Preparing,
            crate::execution::contract::ExecutionLifecycleV1::Running,
            crate::execution::contract::ExecutionLifecycleV1::Failed,
        ],
    )
    .expect("production pre-command proof validation accepts a clean pre-dispatch failure")
}

pub fn pre_command_proof_with_lifecycle(
    handle: &crate::execution::backend::ExecutionHandleV1,
    generation: &str,
    workspace: &crate::execution::contract::WorkspaceRef,
    lifecycle: &[crate::execution::contract::ExecutionLifecycleV1],
) -> anyhow::Result<crate::execution::remote::protocol::PreCommandFailureProofV1> {
    pre_command_proof_with_failure_kind(
        handle,
        generation,
        workspace,
        lifecycle,
        crate::execution::errors::ExecutionErrorKind::EnvironmentUnavailable,
    )
}

pub fn pre_command_proof_with_failure_kind(
    handle: &crate::execution::backend::ExecutionHandleV1,
    generation: &str,
    workspace: &crate::execution::contract::WorkspaceRef,
    lifecycle: &[crate::execution::contract::ExecutionLifecycleV1],
    failure_kind: crate::execution::errors::ExecutionErrorKind,
) -> anyhow::Result<crate::execution::remote::protocol::PreCommandFailureProofV1> {
    use crate::{
        execution::{contract::ExecutionResultV1, errors::ExecutionError},
        persistence::execution_records::{
            ExecutionCleanupStateV1, ExecutionRecordStateV1, ExecutionRecordV1,
        },
    };
    let request = pre_command_request(handle, generation, workspace);
    let record = ExecutionRecordV1 {
        schema_version: 1,
        execution_id: handle.execution_id.clone(),
        request: Some(request),
        project_id: workspace.project_id.clone(),
        task_id: workspace.task_id.clone(),
        target_id: crate::execution::contract::ExecutionTarget::local().target_id,
        controller_target_id: Some(handle.target.target_id.clone()),
        owner_instance_id: Uuid::new_v4().to_string(),
        container_name: Some(format!("koolade-exec-{}", handle.execution_id)),
        workspace_lease_id: None,
        workspace_source_sha: workspace.source_sha.clone(),
        destination_sha: None,
        workspace_manifest: None,
        container_id: None,
        command_id: None,
        command_started: false,
        result: Some(ExecutionResultV1 {
            schema_version: 1,
            execution_id: handle.execution_id.clone(),
            exit_code: None,
            signal: None,
            timed_out: false,
            cancelled: false,
            metrics: crate::execution::contract::ResourceMetricsV1 {
                cpu_millis: 0,
                peak_memory_bytes: 0,
                process_count: 0,
                disk_bytes: 0,
            },
            phase_timings: Default::default(),
            artifacts: Vec::new(),
            failure: Some(ExecutionError::new(
                failure_kind,
                "Worker preparation failed before command start",
                true,
            )),
        }),
        image_digest: format!("sha256:{}", "b".repeat(64)),
        policy_version: "docker-policy-v1".into(),
        lease_generation: 1,
        lease_expires_at_unix_ms: Some(120_000),
        attempt: handle.request_sequence as u32,
        state: ExecutionRecordStateV1::Failed,
        event_cursor: lifecycle.len() as u64,
        output_bytes: 0,
        started_at_unix_ms: 1,
        updated_at_unix_ms: 2,
        ended_at_unix_ms: Some(2),
        exit_code: None,
        artifacts: Vec::new(),
        docker_usage: Default::default(),
        phase_timings: Default::default(),
        cleanup: ExecutionCleanupStateV1::Complete,
    };
    let events = lifecycle
        .iter()
        .copied()
        .enumerate()
        .map(
            |(index, state)| crate::execution::contract::ExecutionEventV1 {
                schema_version: 1,
                execution_id: handle.execution_id.clone(),
                sequence: index as u64 + 1,
                timestamp_unix_ms: index as u64 + 1,
                event: crate::execution::contract::ExecutionEventKindV1::Lifecycle { state },
            },
        )
        .collect::<Vec<_>>();
    crate::execution::remote::protocol::from_worker_evidence(
        &record, &events, handle, generation, workspace,
    )
}

pub fn pre_command_request(
    handle: &crate::execution::backend::ExecutionHandleV1,
    generation: &str,
    workspace: &crate::execution::contract::WorkspaceRef,
) -> crate::execution::contract::ExecutionRequestV1 {
    use crate::execution::{
        contract::{ExecutionModeV1, ExecutionRequestV1, ResourceBudgetV1},
        policy::ExecutionPolicyV1,
    };
    let budget = ResourceBudgetV1 {
        cpu_millis: 1000,
        memory_bytes: 512 * 1024 * 1024,
        process_count: 16,
        temporary_disk_bytes: 64 * 1024 * 1024,
        output_bytes: 4096,
    };
    ExecutionRequestV1 {
        schema_version: 1,
        execution_id: handle.execution_id.clone(),
        authorization_generation: generation.into(),
        project_id: workspace.project_id.clone(),
        task_id: workspace.task_id.clone(),
        target: crate::execution::contract::ExecutionTarget::local(),
        controller_target_id: Some(handle.target.target_id.clone()),
        private_files_attached: false,
        workspace: workspace.clone(),
        destination_sha: None,
        mode: ExecutionModeV1::Implementation,
        image_digest: format!("sha256:{}", "b".repeat(64)),
        argv: vec!["sh".into(), "-s".into()],
        working_directory_relative: ".".into(),
        stdin: Some("printf 'synthetic recovery fixture\\n'\n".into()),
        environment_allowlist: Default::default(),
        resource_budget: budget.clone(),
        deadline_unix_ms: 120_000,
        allowed_service_ports: Default::default(),
        broker_capability_ids: Default::default(),
        dependency_cache_refs: Vec::new(),
        cancellation_generation: 1,
        request_sequence: handle.request_sequence,
        policy: ExecutionPolicyV1::for_mode(
            ExecutionModeV1::Implementation,
            budget,
            Default::default(),
        )
        .unwrap(),
    }
}
