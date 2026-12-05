//! Bind the graph's reconciliation node to its approved plan, native QA and specification history.
use super::*;
pub(crate) mod invocation;
use crate::core::lifecycle::{LifecycleStore, SpecReconciliationStatusV1, SpecRevisionV1};
use sha2::{Digest, Sha256};

pub(crate) struct Assignment {
    pub input: ImplementationInput,
    pub node: String,
    pub directory: String,
    pub qa: qa::Assignment,
    pub request: crate::runtime_qa::QaRunRequestV1,
    pub report: String,
    pub origin: String,
}
pub(crate) fn prepare(
    store: &PlanningStore,
    code: &std::path::Path,
    key: DefinitionKey,
    execution: Uuid,
    cancel: std::sync::Arc<AtomicBool>,
) -> anyhow::Result<Assignment> {
    let (qa, request, report, origin) =
        LifecycleStore::new(store).observe_workflow_qa(code, key, execution, cancel)?;
    let def = StoredDefinition::load_for_execution(store, key)?;
    let node = def
        .graph
        .nodes()
        .iter()
        .find(|n| {
            n.arguments
                .get("capability")
                .and_then(|value| value.as_str())
                == Some("specification.reconcile")
        })
        .ok_or_else(|| anyhow::anyhow!("workflow has no specification reconciliation activity"))?;
    anyhow::ensure!(
        node.arguments["inputs"]["qa_evidence"]["node"].as_str() == Some(qa.node.as_str()),
        "reconciliation consumes a different QA result"
    );
    let view = ExecutionView::replay(
        &def.graph,
        execution,
        &WorkflowJournal::open(store, key, execution)?.read()?,
    )
    .map_err(anyhow::Error::msg)?;
    let input = match view.nodes[&node.node_id] {
        NodeStatus::Pending | NodeStatus::Running => {
            dispatch::start(store, key, execution, |n| n.node_id == node.node_id)?
        }
        NodeStatus::Succeeded | NodeStatus::Waiting => {
            dispatch::checked_input(store, key, execution)?
        }
    };
    let directory = format!("{}/results/{execution}/{}", key.directory(), node.node_id);
    Ok(Assignment {
        input,
        qa,
        request,
        report,
        origin,
        node: node.node_id.clone(),
        directory,
    })
}
pub(crate) fn record(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    a: &Assignment,
    revision: &SpecRevisionV1,
) -> anyhow::Result<super::super::PlanningStage> {
    let lifecycle = LifecycleStore::new(store);
    let current = lifecycle
        .load_spec_revision(&a.qa.feature)?
        .ok_or_else(|| anyhow::anyhow!("native specification history is missing"))?;
    anyhow::ensure!(
        current == *revision
            && revision.origin_events.contains(&a.origin)
            && revision.feature_uid == a.qa.feature
            && revision.implementation_head_sha.as_ref() == Some(&a.qa.head)
            && revision.content_hash
                == crate::core::lifecycle::product_spec::current_product_hash(store)?,
        "specification history no longer matches the reviewed workflow revision"
    );
    let provider = invocation::verify(store, a, revision)?;
    let passed = revision.reconciliation_status == SpecReconciliationStatusV1::Synchronized
        && revision.approved_target_hash.as_ref() == Some(&a.qa.plan);
    let bytes = serde_json::to_vec(
        &serde_json::json!({"origin":a.origin,"report":a.report,"revision":revision,"node":a.node,"provider":provider}),
    )?;
    let hash = format!("{:x}", Sha256::digest(&bytes));
    let path = format!("{}/spec_result-{}.json", a.directory, revision.seq);
    match store.atomic_create(&path, &bytes) {
        Ok(()) => {}
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            anyhow::ensure!(
                artifacts::read(store, &path)? == bytes,
                "saved reconciliation result changed"
            )
        }
        Err(error) => return Err(error.into()),
    }
    let journal = WorkflowJournal::open(store, key, execution)?;
    let events = journal.read()?;
    let already_recorded = events.iter().any(|event| {
        matches!(&event.transition, Transition::SpecificationReconciled {
            node, qa, digest, sequence, synchronized
        } if node == &a.node && qa == &a.report && digest == &hash
            && *sequence == revision.seq && *synchronized == passed)
    });
    if !already_recorded {
        journal.append(ObservedEvent {
            schema_version: 1,
            execution,
            graph_digest: a.qa.graph.clone(),
            sequence: events.len() as u64 + 1,
            observed_at: chrono::Utc::now(),
            transition: Transition::SpecificationReconciled {
                node: a.node.clone(),
                qa: a.report.clone(),
                digest: hash,
                sequence: revision.seq,
                synchronized: passed,
            },
        })?;
    }
    Ok(if passed {
        super::super::PlanningStage::SpecificationReconciled
    } else {
        super::super::PlanningStage::SpecificationFindings {
            sequence: revision.seq,
        }
    })
}
