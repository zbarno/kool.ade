//! Authorize one fresh QA run on the same independently reviewed artifacts.
use super::*;
use crate::runtime_qa::{QaOutcome, QaRunRequestV1};

pub(crate) fn replacement_request(original: &QaRunRequestV1) -> anyhow::Result<QaRunRequestV1> {
    let mut next = original.clone();
    let retry = |identity: &str| -> anyhow::Result<String> {
        let previous = Uuid::parse_str(identity)?;
        Ok(Uuid::new_v5(&previous, b"workflow-runtime-qa-retry-v1").to_string())
    };
    next.qa_run_id = retry(&original.qa_run_id)?;
    next.execution_session_id = retry(&original.execution_session_id)?;
    Ok(next)
}

pub(crate) fn prepare(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
) -> anyhow::Result<()> {
    let journal = WorkflowJournal::open(store, key, execution)?;
    let events = journal.read()?;
    let definition = StoredDefinition::load_for_execution(store, key)?;
    let view =
        ExecutionView::replay(&definition.graph, execution, &events).map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        view.control.allows_dispatch(),
        "Resume the workflow before retrying QA"
    );
    let (node, prior_request, prior_report) = events
        .iter()
        .rev()
        .find_map(|event| {
            if let Transition::RuntimeQaReported {
                node,
                request,
                digest,
                outcome,
            } = &event.transition
                && matches!(
                    outcome,
                    QaOutcome::Incomplete | QaOutcome::InfrastructureBlocked
                )
            {
                Some((node, request, digest))
            } else {
                None
            }
        })
        .ok_or_else(|| anyhow::anyhow!("Runtime QA has no retryable prior report"))?;
    anyhow::ensure!(
        view.nodes.get(node) == Some(&NodeStatus::Waiting)
            && !view.runtime_qa_retried.contains(node),
        "Runtime QA already used its retry or is no longer awaiting one"
    );
    let original = recipes::read_request(store, key, execution, node, prior_request)?;
    let directory = format!("{}/results/{execution}/{node}", key.directory());
    artifacts::attempt_evidence::read(store, &directory, "qa_report", prior_report)?;
    let request = replacement_request(&original)?;
    let digest = artifacts::attempt_evidence::write(
        store,
        &directory,
        "runtime_request_ref",
        &serde_json::to_vec(&request)?,
    )?;
    journal.append(ObservedEvent {
        schema_version: 1,
        execution,
        graph_digest: definition.graph.digest().into(),
        sequence: events.len() as u64 + 1,
        observed_at: chrono::Utc::now(),
        transition: Transition::RuntimeQaRetryPrepared {
            node: node.clone(),
            prior_report: prior_report.clone(),
            request: digest,
        },
    })?;
    Ok(())
}
