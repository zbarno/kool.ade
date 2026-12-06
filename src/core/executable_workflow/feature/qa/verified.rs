//! Resolve the native evidence and private dispatch claim underlying a passed workflow QA node.
use super::*;
use crate::runtime_qa::{QaOutcome, QaRunRequestV1, RuntimeQaStore};

pub(crate) fn passed(
    store: &PlanningStore,
    code: &Path,
    key: DefinitionKey,
    execution: Uuid,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<(Assignment, QaRunRequestV1, String)> {
    let journal = WorkflowJournal::open(store, key, execution)?;
    let events = journal.read()?;
    let definition = StoredDefinition::load(store, key)?;
    let view =
        ExecutionView::replay(&definition.graph, execution, &events).map_err(anyhow::Error::msg)?;
    let (node, request_sha, report_sha) = events
        .iter()
        .rev()
        .find_map(|event| match &event.transition {
            Transition::RuntimeQaReported {
                node,
                request,
                digest,
                outcome: QaOutcome::Pass,
            } => Some((node, request, digest)),
            _ => None,
        })
        .ok_or_else(|| anyhow::anyhow!("independent Runtime QA has not passed"))?;
    anyhow::ensure!(
        view.nodes.get(node) == Some(&NodeStatus::Succeeded)
            && view.artifacts.get(node).and_then(|a| a.get("evidence_ref")) == Some(report_sha),
        "QA node has no current passing evidence"
    );
    let assignment = prepare(store, code, key, execution, cancel)?;
    let request = recipes::read_request(store, key, execution, node, request_sha)?;
    anyhow::ensure!(
        assignment.node == *node
            && request.code_head_sha == assignment.head
            && request.review_subject_sha256 == assignment.review_subject
            && request.approved_spec_hash == assignment.plan,
        "reviewed integration or approved specification changed after QA"
    );
    let scoped = assignment.runtime_store(store, key)?;
    let claim = scoped.read(format!("driver-claims/{}.json", request.qa_run_id))?;
    let qa = RuntimeQaStore::new(
        RuntimeQaStore::local_root_for_workspace(store.project_id).map_err(anyhow::Error::msg)?,
    );
    let (bytes, outcome) = report::report_bytes(&request, &qa, request_sha, &claim)?;
    let directory = format!("{}/results/{execution}/{node}", key.directory());
    let saved = artifacts::attempt_evidence::read(store, &directory, "qa_report", report_sha)?;
    anyhow::ensure!(
        outcome == QaOutcome::Pass
            && saved == bytes
            && format!("{:x}", Sha256::digest(&bytes)) == *report_sha,
        "saved report, native QA evidence, or dispatch claim changed"
    );
    Ok((assignment, request, report_sha.clone()))
}
