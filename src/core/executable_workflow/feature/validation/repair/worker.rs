use super::*;
use crate::{
    core::implementation::RepairAllocation,
    execution::contract::WorkspaceRef,
    harness::{AiHarness, ExecutionMode, PlanningRequest, prompt_catalog::PromptManifest},
};

#[derive(Debug)]
struct RepairFence {
    store: PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    node: String,
    failed: String,
    operation: Uuid,
    cancel: Arc<AtomicBool>,
}

impl AuthorizationGenerationVerifier for RepairFence {
    fn generation(&self) -> String {
        self.operation.to_string()
    }

    fn verify(&self, generation: &str) -> Result<(), ExecutionError> {
        let check = || -> anyhow::Result<()> {
            anyhow::ensure!(
                !self.cancel.load(Ordering::Acquire) && generation == self.generation(),
                "repair cancelled or superseded"
            );
            dispatch::checked_input(&self.store, self.key, self.execution)?;
            let def = StoredDefinition::load_for_execution(&self.store, self.key)?;
            let events = WorkflowJournal::open(&self.store, self.key, self.execution)?.read()?;
            let view = ExecutionView::replay(&def.graph, self.execution, &events)
                .map_err(anyhow::Error::msg)?;
            anyhow::ensure!(
                view.nodes.get(&self.node) == Some(&NodeStatus::Waiting)
                    && view
                        .artifacts
                        .get(&self.node)
                        .and_then(|a| a.get("failed_validation_ref"))
                        == Some(&self.failed),
                "failed validation is no longer active"
            );
            Ok(())
        };
        check().map_err(|e| {
            ExecutionError::new(ExecutionErrorKind::PolicyDenied, e.to_string(), false)
        })
    }
}

#[derive(serde::Deserialize)]
struct Messages {
    system: String,
    user: String,
    manifest: PromptManifest,
}

/// Reopen an authoritative failure before claiming its single external invocation.
/// An interrupted invocation leaves the worktree and claim available for reconciliation.
pub(crate) fn run(
    store: &PlanningStore,
    code: &Path,
    key: DefinitionKey,
    execution: Uuid,
    cancel: Arc<AtomicBool>,
    harness: &dyn AiHarness,
) -> anyhow::Result<()> {
    let input = dispatch::checked_input(store, key, execution)?;
    let def = StoredDefinition::load_for_execution(store, key)?;
    let node = def
        .graph
        .nodes()
        .iter()
        .find(|n| n.node_type == NodeType::RepairLoop)
        .ok_or_else(|| anyhow::anyhow!("validation loop is missing"))?;
    let events = WorkflowJournal::open(store, key, execution)?.read()?;
    let view = ExecutionView::replay(&def.graph, execution, &events).map_err(anyhow::Error::msg)?;
    let Some(failed) = view
        .artifacts
        .get(&node.node_id)
        .and_then(|a| a.get("failed_validation_ref"))
    else {
        return Ok(());
    };
    let number = validation_attempt::number(&events, &node.node_id, Some(failed))?;
    let limit = node.arguments["max_attempts"]
        .as_u64()
        .ok_or_else(|| anyhow::anyhow!("validation attempt limit missing"))?;
    if number as u64 >= limit {
        return Ok(());
    }
    let attempt = format!(
        "{}/results/{execution}/{}/attempt-{number}",
        key.directory(),
        node.node_id
    );
    let bytes = artifacts::read(store, &format!("{attempt}/result.json"))?;
    anyhow::ensure!(
        format!("{:x}", Sha256::digest(&bytes)) == *failed,
        "failed validation evidence changed"
    );
    let evidence: Evidence = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(
        !evidence.recorded_verdict("failed_validation_ref")?,
        "expected an observed failure"
    );
    verify_logs(store, &attempt, &evidence)?;
    let Some((index, exit_code)) = failure(&evidence.checks) else {
        return Ok(());
    };
    prepare(store, &attempt, &input, &evidence, failed, number + 1)?;
    let messages: Messages = serde_json::from_slice(&instructions::prepare(
        store, &input, &evidence, failed, index, exit_code,
    )?)?;
    let operation = Uuid::new_v5(&Uuid::parse_str(&evidence.operation)?, failed.as_bytes());
    let fence = Arc::new(RepairFence {
        store: store.clone(),
        key,
        execution,
        node: node.node_id.clone(),
        failed: failed.clone(),
        operation,
        cancel: cancel.clone(),
    });
    let generation = fence.generation();
    fence.verify(&generation)?;
    let assignment = RepairAllocation {
        store,
        code,
        execution,
        operation,
        intent: &input.git_intent,
        failed_head: &evidence.head,
        cancel: cancel.clone(),
        fence: fence.clone(),
    };
    let allocation = assignment.open()?;
    let harness = allocation.capture(harness, code, &input.snapshot.feature_id, key.task_intent);
    let request = PlanningRequest {
        mode: ExecutionMode::Implementation,
        task_id: Some(key.task_intent.to_string()),
        execution_workspace: Some(WorkspaceRef {
            project_id: store.project_id.to_string(),
            task_id: key.task_intent.to_string(),
            source_sha: evidence.head.clone(),
        }),
        investigation_authorization: None,
        destination_sha: Some(allocation.destination.clone()),
        authorization_verifier: Some(fence.clone()),
        prompt_manifest: Some(messages.manifest),
        reasoning_level: "medium".into(),
        telemetry_phase: Some("repair".into()),
        repo_root: allocation.path,
        runtime_config_source: Some(allocation.source),
        prompt_body: messages.user,
        system_instructions: messages.system,
        timeout: crate::core::turn::configured_turn_timeout(),
        progress_tx: std::sync::mpsc::channel().0,
        cancel,
        review_identity: None,
        selected_reference: None,
        planner_reference_context: None,
        computer_use: None,
    };
    let intent = serde_json::to_vec(&(operation, failed, &evidence.head, &allocation.destination))?;
    let claim = format!("{attempt}/repair-dispatch.json");
    let result = format!("{attempt}/repair-provider-result.json");
    let response_bytes = match store.atomic_create(&claim, &intent) {
        Ok(()) => {
            fence.verify(&generation)?;
            let started = chrono::Utc::now();
            let response = crate::harness::workflow_response::invoke_prepared(
                store, &harness, request, &crate::core::executable_workflow::usage::ProviderAttempt {
                    definition: key, execution, operation: crate::core::executable_workflow::usage::ProviderOperation::ValidationRepair {
                        node: node.node_id.clone(), failed_attempt: number,
                    },
                },
            );
            let author = harness.current_execution_identity();
            let bytes = serde_json::to_vec(&serde_json::json!({
                "operation":operation, "started_at":started,"ended_at":chrono::Utc::now(),
                "failed_head":evidence.head, "failed_validation_ref":failed,
                "author_run":author.as_ref().map(|a| &a.execution_id), "author_session":author.as_ref().map(|a| &a.session_id),
                "provider_report":response.as_ref().ok(),
                "error":response.as_ref().err().map(|e|e.to_string()),
            }))?;
            store.atomic_create(&result, &bytes)?;
            bytes
        }
        Err(StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            anyhow::ensure!(
                store.read(&claim)? == intent,
                "repair dispatch assignment changed"
            );
            store.read(&result).map_err(|_|anyhow::anyhow!("repair was dispatched without a recorded response; reconcile the existing worktree before retrying"))?
        }
        Err(e) => return Err(e.into()),
    };
    fence.verify(&generation)?;
    let saved: serde_json::Value = serde_json::from_slice(&response_bytes)?;
    anyhow::ensure!(
        saved["operation"] == generation
            && saved["failed_head"] == evidence.head
            && saved["failed_validation_ref"] == *failed,
        "provider response belongs to another repair"
    );
    let report = saved["provider_report"].as_str().ok_or_else(|| {
        anyhow::anyhow!("repair provider returned no report; inspect its recorded diagnostics")
    })?;
    let json = crate::harness::pi_extract::extract_json_object(report)
        .ok_or_else(|| anyhow::anyhow!("repair provider returned no structured report"))?;
    use crate::harness::prompt_catalog::{PromptRole, RoleOutputV1, WorkStatus, validate_output};
    let RoleOutputV1::WorkResult(work) =
        validate_output(PromptRole::RepairWorker, &json, None).map_err(anyhow::Error::msg)?
    else {
        anyhow::bail!("unexpected repair output")
    };
    anyhow::ensure!(
        matches!(work.status, WorkStatus::Complete),
        "repair worker is blocked: {}",
        work.summary
    );
    let candidate = assignment.retain_candidate()?;
    let receipt = serde_json::to_vec(&serde_json::json!({
        "operation":operation,"failed_validation_ref":failed,"failed_head":evidence.head,"head":candidate,
        "response_sha256":format!("{:x}",Sha256::digest(&response_bytes)),"author_run":saved["author_run"],"author_session":saved["author_session"],
    }))?;
    immutable(store, &format!("{attempt}/repair-candidate.json"), &receipt)?;
    fence.verify(&generation)?;
    let journal = WorkflowJournal::open(store, key, execution)?;
    crate::core::executable_workflow::feature::observation::append(
        &journal,
        ObservedEvent {
            schema_version: 1,
            execution,
            graph_digest: def.graph.digest().to_owned(),
            sequence: events.len() as u64 + 1,
            observed_at: chrono::Utc::now(),
            transition: Transition::ValidationRepairApplied {
                node: node.node_id.clone(),
                failed: failed.clone(),
                candidate: format!("{:x}", Sha256::digest(&receipt)),
                next_attempt: number + 1,
            },
        },
    )?;
    Ok(())
}
