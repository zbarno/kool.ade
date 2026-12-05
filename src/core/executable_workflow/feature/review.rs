//! Request an independent review of the validated integration commit once per attempt.
use super::*;
use crate::{
    core::implementation::{AggregateContext, AggregateReview},
    harness::{AiHarness, ReviewExecutionIdentity},
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path, sync::Arc};

pub(crate) fn run(
    store: &PlanningStore,
    code: &Path,
    key: DefinitionKey,
    execution: Uuid,
    cancel: Arc<AtomicBool>,
    harness: &dyn AiHarness,
) -> anyhow::Result<bool> {
    Ok(resolve(store, code, key, execution, cancel, Some(harness))?.approved())
}

/// Rebuild a recorded aggregate review for a downstream gate without a provider dispatch.
pub(super) fn resolve(
    store: &PlanningStore,
    code: &Path,
    key: DefinitionKey,
    execution: Uuid,
    cancel: Arc<AtomicBool>,
    harness: Option<&dyn AiHarness>,
) -> anyhow::Result<AggregateReview> {
    let definition = StoredDefinition::load_for_execution(store, key)?;
    let graph = &definition.graph;
    let node = graph
        .nodes()
        .iter()
        .find(|n| n.node_type == NodeType::ReviewLoop)
        .ok_or_else(|| anyhow::anyhow!("aggregate review is missing"))?;
    let id = &node.node_id;
    let journal = WorkflowJournal::open(store, key, execution)?;
    let lock_path = store.resolve(Path::new(&format!(
        "{}/executions/{execution}-review.lock",
        key.directory()
    )))?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path)?;
    lock.lock()?;
    anyhow::ensure!(
        validation::run(store, code, key, execution, cancel.clone())?,
        "integrated validation did not pass"
    );
    let events = journal.read()?;
    let view = ExecutionView::replay(graph, execution, &events).map_err(anyhow::Error::msg)?;
    let recorded = match view.nodes[id] {
        NodeStatus::Succeeded => Some("evidence_ref"),
        NodeStatus::Waiting => Some("review_findings_ref"),
        _ => None,
    };
    anyhow::ensure!(
        recorded.is_some() || harness.is_some(),
        "aggregate review has no recorded result"
    );
    let input = if recorded.is_some() {
        implementation_input(store, key, execution)?
    } else {
        dispatch::start(store, key, execution, |n| {
            n.node_type == NodeType::ReviewLoop
        })?
    };
    let validator = node.arguments["subject"]["node"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing validation producer"))?;
    let validation = &view.artifacts[validator]["validated_work_ref"];
    let group = graph
        .nodes()
        .iter()
        .find(|n| n.node_id == validator)
        .and_then(|n| n.arguments["subject"]["node"].as_str())
        .ok_or_else(|| anyhow::anyhow!("missing group subject"))?;
    let directory = format!("{}/results/{execution}", key.directory());
    let merged = artifacts::read(store, &format!("{directory}/{group}/merged_work_ref.json"))?;
    anyhow::ensure!(
        format!("{:x}", Sha256::digest(&merged)) == view.artifacts[group]["merged_work_ref"],
        "integrated work changed"
    );
    #[derive(serde::Deserialize)]
    struct Work {
        commit: String,
        heads: BTreeMap<String, String>,
    }
    let Work { commit, heads } = serde_json::from_slice(&merged)?;
    let revision = validation::repaired_revision(store, &directory, validator, &commit, &events)?;
    let commit = revision.head;
    let validation_attempt = validation_attempt::number(&events, validator, Some(validation))?;
    let report = artifacts::read(
        store,
        &format!("{directory}/{validator}/attempt-{validation_attempt}/result.json"),
    )?;
    anyhow::ensure!(
        format!("{:x}", Sha256::digest(&report)) == *validation,
        "verified test evidence changed"
    );
    let intent = serde_json::to_vec(&(
        1_u16,
        execution,
        graph.digest(),
        id,
        1_u8,
        validation,
        &commit,
        &input.snapshot.content_hash,
    ))?;
    let run = Uuid::new_v5(&execution, &intent);
    let reviewer = ReviewExecutionIdentity {
        execution_id: run.to_string(),
        session_id: Uuid::new_v5(&run, b"independent-code-review-session").to_string(),
        runtime_qa_screenshot_review: None,
    };
    let attempt = format!("{directory}/{id}/attempt-1");
    let result_path = format!("{attempt}/result.json");
    let context = || -> anyhow::Result<AggregateContext<'_>> {
        Ok(AggregateContext {
            execution,
            store,
            code,
            input: &input,
            head: &commit,
            heads: &heads,
            repair_authors: &revision.authors,
            report: std::str::from_utf8(&report)?,
            validation,
            reviewer: &reviewer,
            attempt: super::super::usage::ProviderAttempt {
                definition: key,
                execution,
                operation: super::super::usage::ProviderOperation::AggregateReview {
                    node: id.clone(),
                },
            },
            harness,
            cancel: cancel.clone(),
        })
    };
    let restore = || -> anyhow::Result<(AggregateReview, Vec<u8>)> {
        anyhow::ensure!(
            store.read(format!("{attempt}/intent.json"))? == intent,
            "review dispatch identity changed"
        );
        let bytes = artifacts::read(store,&result_path).map_err(|_|anyhow::anyhow!("a review was dispatched without its result; reconcile the provider outcome before retrying"))?;
        let prior: AggregateReview = serde_json::from_slice(&bytes)?;
        Ok((
            crate::core::implementation::review_aggregate(context()?, Some(&prior))?,
            bytes,
        ))
    };
    if let Some(output) = recorded {
        let (review, bytes) = restore()?;
        anyhow::ensure!(
            view.artifacts[id][output] == format!("{:x}", Sha256::digest(&bytes))
                && review.approved() == (output == "evidence_ref"),
            "recorded review evidence changed"
        );
        return Ok(review);
    }
    anyhow::ensure!(!cancel.load(Ordering::Acquire), "review cancelled");
    let (review, bytes) = match store.atomic_create(format!("{attempt}/intent.json"), &intent) {
        Ok(()) => {
            let result = crate::core::implementation::review_aggregate(context()?, None)?;
            let bytes = serde_json::to_vec(&result)?;
            store.atomic_create(&result_path, &bytes)?;
            (result, bytes)
        }
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            restore()?
        }
        Err(error) => return Err(error.into()),
    };
    anyhow::ensure!(
        !cancel.load(Ordering::Acquire) && implementation_input(store, key, execution)? == input,
        "review authority changed before acceptance"
    );
    let approved = review.approved();
    journal.append(ObservedEvent {
        schema_version: 1,
        execution,
        graph_digest: graph.digest().to_owned(),
        sequence: journal.read()?.len() as u64 + 1,
        observed_at: chrono::Utc::now(),
        transition: Transition::IntegrationReviewed {
            node: id.clone(),
            subject: validation.clone(),
            digest: format!("{:x}", Sha256::digest(&bytes)),
            approved,
        },
    })?;
    Ok(review)
}
