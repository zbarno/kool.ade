//! Immutable evidence for the build, tests and startup observed on the reviewed revision.
use super::*;
use crate::project_runtime::RuntimeReceiptV1;

#[derive(Serialize)]
pub(crate) struct RecipeEvidence<'a> {
    pub assignment: &'a str,
    pub head: &'a str,
    pub target: &'a str,
    pub manifest_revision: u64,
    pub build: &'a RuntimeReceiptV1,
    pub tests: Vec<&'a RuntimeReceiptV1>,
    pub start: &'a RuntimeReceiptV1,
    pub snapshot_sha256: String,
}

impl RecipeEvidence<'_> {
    pub(crate) fn digest(&self) -> anyhow::Result<String> {
        Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(self)?)))
    }
}

pub(crate) fn record(
    store: &PlanningStore,
    key: DefinitionKey,
    assignment: &Assignment,
    evidence: &RecipeEvidence<'_>,
    request: &crate::runtime_qa::QaRunRequestV1,
) -> anyhow::Result<()> {
    let execution = assignment.execution;
    let node = &assignment.node;
    let current = load_current(store, key, execution, evidence.assignment)?;
    anyhow::ensure!(
        current == *assignment && evidence.head == assignment.head,
        "Runtime QA assignment changed during artifact verification"
    );
    let bytes = serde_json::to_vec(evidence)?;
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let request_bytes = serde_json::to_vec(request)?;
    let dir = format!("{}/results/{execution}/{node}", key.directory());
    let request_digest =
        artifacts::attempt_evidence::write(store, &dir, "runtime_request_ref", &request_bytes)?;
    let path = format!("{dir}/runtime_artifacts_ref.json");
    match store.atomic_create(&path, &bytes) {
        Ok(()) => {}
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            anyhow::ensure!(
                artifacts::read(store, &path)? == bytes,
                "saved runtime artifact evidence differs from the recovered receipts"
            );
        }
        Err(error) => return Err(error.into()),
    }
    let definition = StoredDefinition::load(store, key)?;
    let journal = WorkflowJournal::open(store, key, execution)?;
    let events = journal.read()?;
    let view =
        ExecutionView::replay(&definition.graph, execution, &events).map_err(anyhow::Error::msg)?;
    if let Some(previous) = view
        .artifacts
        .get(node)
        .and_then(|a| a.get("runtime_artifacts_ref"))
    {
        anyhow::ensure!(
            previous == &digest
                && view.artifacts[node].get("runtime_request_ref") == Some(&request_digest),
            "observed runtime artifact evidence changed"
        );
        return Ok(());
    }
    journal.append(ObservedEvent {
        schema_version: 1,
        execution,
        graph_digest: assignment.graph.clone(),
        sequence: events.len() as u64 + 1,
        observed_at: chrono::Utc::now(),
        transition: Transition::RuntimeArtifactsVerified {
            node: node.clone(),
            assignment: evidence.assignment.to_owned(),
            digest,
            request: request_digest,
        },
    })?;
    Ok(())
}

/// Resolve the immutable request at an observed event, including during historical replay.
pub(crate) fn read_request(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    node: &str,
    digest: &str,
) -> anyhow::Result<crate::runtime_qa::QaRunRequestV1> {
    let definition = StoredDefinition::load(store, key)?;
    let events = WorkflowJournal::open(store, key, execution)?.read()?;
    let view =
        ExecutionView::replay(&definition.graph, execution, &events).map_err(anyhow::Error::msg)?;
    let fields = view
        .artifacts
        .get(node)
        .ok_or_else(|| anyhow::anyhow!("missing observed QA artifacts"))?;
    anyhow::ensure!(
        events.iter().any(|event| match &event.transition {
            Transition::RuntimeArtifactsVerified {
                node: current,
                request,
                ..
            }
            | Transition::RuntimeQaRetryPrepared {
                node: current,
                request,
                ..
            } => {
                current == node && request == digest
            }
            _ => false,
        }),
        "QA request is not recorded for this node"
    );
    let dir = format!("{}/results/{execution}/{node}", key.directory());
    let bytes = artifacts::attempt_evidence::read(store, &dir, "runtime_request_ref", digest)?;
    let request: crate::runtime_qa::QaRunRequestV1 = serde_json::from_slice(&bytes)?;
    request.require_runnable().map_err(anyhow::Error::msg)?;
    let subject = request
        .workflow_subject
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("missing workflow QA subject"))?;
    for (name, hash, file) in [
        (
            "qa_assignment_ref",
            &subject.assignment_sha256,
            "assignment",
        ),
        (
            "runtime_artifacts_ref",
            &subject.artifact_evidence_sha256,
            "runtime_artifacts_ref",
        ),
    ] {
        let proof = artifacts::read(store, &format!("{dir}/{file}.json"))?;
        anyhow::ensure!(
            fields.get(name) == Some(hash) && format!("{:x}", Sha256::digest(&proof)) == *hash,
            "reviewed QA input changed"
        );
    }
    anyhow::ensure!(
        request.parent_task_uid == key.task_intent.to_string(),
        "QA request belongs to another task"
    );
    Ok(request)
}
