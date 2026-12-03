//! Record a validated native QA report against the exact graph request.
use super::*;
use crate::runtime_qa::{QaOutcome, QaRunRequestV1, RuntimeQaStore};

pub(crate) fn record(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    expected: &QaRunRequestV1,
    qa: &RuntimeQaStore,
    claim: &[u8],
) -> anyhow::Result<QaOutcome> {
    let journal = WorkflowJournal::open(store, key, execution)?;
    let events = journal.read()?;
    let (node, request_digest) = events
        .iter()
        .find_map(|e| match &e.transition {
            Transition::RuntimeArtifactsVerified { node, request, .. } => Some((node, request)),
            _ => None,
        })
        .ok_or_else(|| anyhow::anyhow!("workflow has no verified QA request"))?;
    anyhow::ensure!(
        recipes::read_request(store, key, execution, node, request_digest)? == *expected,
        "QA request changed before report acceptance"
    );
    let (bytes, outcome) = report_bytes(expected, qa, request_digest, claim)?;
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let path = format!(
        "{}/results/{execution}/{node}/qa_report.json",
        key.directory()
    );
    match store.atomic_create(&path, &bytes) {
        Ok(()) => {}
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            anyhow::ensure!(
                artifacts::read(store, &path)? == bytes,
                "saved QA report binding changed"
            );
        }
        Err(error) => return Err(error.into()),
    }
    if let Some((recorded, prior_outcome)) = events.iter().find_map(|e| match &e.transition {
        Transition::RuntimeQaReported {
            node: n,
            request,
            digest,
            outcome,
        } if n == node && request == request_digest => Some((digest, *outcome)),
        _ => None,
    }) {
        anyhow::ensure!(
            recorded == &digest && prior_outcome == outcome,
            "recorded QA result changed"
        );
    } else {
        let definition = StoredDefinition::load(store, key)?;
        journal.append(ObservedEvent {
            schema_version: 1,
            execution,
            graph_digest: definition.graph.digest().into(),
            sequence: events.len() as u64 + 1,
            observed_at: chrono::Utc::now(),
            transition: Transition::RuntimeQaReported {
                node: node.clone(),
                request: request_digest.clone(),
                digest,
                outcome,
            },
        })?;
    }
    Ok(outcome)
}

pub(super) fn report_bytes(
    expected: &QaRunRequestV1,
    qa: &RuntimeQaStore,
    request_digest: &str,
    claim: &[u8],
) -> anyhow::Result<(Vec<u8>, QaOutcome)> {
    let (request, scenarios, _, result) = qa
        .load_current_run(&expected.qa_run_id)
        .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        request == *expected,
        "QA report belongs to a different request"
    );
    let subject = request
        .workflow_subject
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("missing workflow QA subject"))?;
    let approved = qa
        .load_approved_scenario_proposal(expected, subject.manifest_revision)
        .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        scenarios == approved.scenarios
            && request.reviewer_is_independent(
                &result.reviewer_execution_id,
                &result.reviewer_session_id
            ),
        "QA report differs from its approved scenarios or implementation authors participated in QA"
    );
    let receipt = match result.outcome {
        QaOutcome::Pass | QaOutcome::Fail => Some(
            qa.load_gate_receipt(&request.qa_run_id)
                .map_err(anyhow::Error::msg)?,
        ),
        _ => None,
    };
    let bytes = serde_json::to_vec(&serde_json::json!({
        "run":request.qa_run_id, "code":request.code_head_sha,"request":request_digest,
        "claim": format!("{:x}",Sha256::digest(claim)), "scenarios":approved.scenario_sha256,
        "evidence":result.evidence_manifest_sha256,"result":format!("{:x}",Sha256::digest(serde_json::to_vec(&result)?)),
        "outcome":result.outcome,"receipt":receipt,
    }))?;
    Ok((bytes, result.outcome))
}
