//! Freeze the reviewed evidence needed by the controller's PR preparation workflow.
use super::*;
mod eligibility;
use crate::core::lifecycle::{LifecycleStore, SpecReconciliationStatusV1};
pub(crate) use eligibility::{PublicationCandidate, publication_scope};
use sha2::{Digest, Sha256};
use std::{path::Path, sync::Arc};

/// The first nonempty heading or line is already included in every saved PR proposal.
pub(super) fn proposed_title(body: &str) -> anyhow::Result<String> {
    let first = body
        .lines()
        .map(|line| line.trim().trim_start_matches('#').trim())
        .find(|line| !line.is_empty())
        .ok_or_else(|| anyhow::anyhow!("PR proposal has no title"))?;
    Ok(first.chars().take(120).collect())
}

pub(crate) fn prepare(
    store: &PlanningStore,
    code: &Path,
    key: DefinitionKey,
    execution: Uuid,
    cancel: Arc<AtomicBool>,
    harness: &dyn crate::harness::AiHarness,
) -> anyhow::Result<super::super::PlanningStage> {
    let a = reconciliation::prepare(store, code, key, execution, cancel.clone())?;
    let def = StoredDefinition::load(store, key)?;
    let journal = WorkflowJournal::open(store, key, execution)?;
    let view = ExecutionView::replay(&def.graph, execution, &journal.read()?)
        .map_err(anyhow::Error::msg)?;
    let node = def
        .graph
        .nodes()
        .iter()
        .find(|n| {
            n.arguments
                .get("capability")
                .and_then(|value| value.as_str())
                == Some("github.publish_pr_if_authorized")
        })
        .ok_or_else(|| anyhow::anyhow!("workflow lacks a publication activity"))?;
    let inputs = &node.arguments["inputs"];
    let evidence = |field: &str, output: &str| -> anyhow::Result<&String> {
        let producer = inputs[field]["node"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("missing publication input {field}"))?;
        anyhow::ensure!(
            inputs[field]["output"] == output
                && view.nodes.get(producer) == Some(&NodeStatus::Succeeded),
            "publication input {field} is incomplete"
        );
        view.artifacts
            .get(producer)
            .and_then(|outputs| outputs.get(output))
            .ok_or_else(|| anyhow::anyhow!("missing verified publication evidence for {field}"))
    };
    let spec = evidence("reconciliation", "result_ref")?;
    anyhow::ensure!(
        inputs["reconciliation"]["node"] == a.node
            && inputs["qa"]["node"] == a.qa.node
            && evidence("review", "evidence_ref")? == &a.qa.review_evidence
            && evidence("qa", "evidence_ref")? == &a.report,
        "publication evidence belongs to different work"
    );
    let lifecycle = LifecycleStore::new(store);
    lifecycle.ensure_product_specification_current(&a.qa.feature)?;
    let revision = lifecycle
        .load_spec_revision(&a.qa.feature)?
        .ok_or_else(|| anyhow::anyhow!("missing reconciliation revision"))?;
    anyhow::ensure!(
        revision.reconciliation_status == SpecReconciliationStatusV1::Synchronized
            && revision.approved_target_hash.as_ref() == Some(&a.qa.plan)
            && revision.implementation_head_sha.as_ref() == Some(&a.qa.head)
            && revision.origin_events.contains(&a.origin),
        "current specification differs from the reconciled workflow"
    );
    anyhow::ensure!(journal.read()?.iter().any(|event| matches!(&event.transition, Transition::SpecificationReconciled{node,digest,sequence,synchronized:true,qa}
        if node==&a.node && digest==spec && *sequence==revision.seq && qa==&a.report)), "publication requires the current native reconciliation revision");
    anyhow::ensure!(
        reconciliation::record(store, key, execution, &a, &revision)?
            == super::super::PlanningStage::SpecificationReconciled,
        "native reconciliation evidence changed"
    );
    let (_, branch) = crate::core::implementation::prepare_workflow_clone(
        store,
        code,
        execution,
        &a.input.git_intent,
        cancel.clone(),
    )?;
    let intent = &a.input.git_intent;
    anyhow::ensure!(
        branch != intent.destination_ref && !cancel.load(Ordering::Acquire),
        "publication branch conflicts with the destination or preparation was cancelled"
    );
    let checkout = crate::core::implementation::workflow_qa_checkout(
        store,
        code,
        execution,
        intent,
        &a.qa.head,
        cancel.clone(),
    )?;
    let (destination, changes) = crate::core::implementation::workflow_publication_changes(
        checkout.path(),
        store,
        code,
        intent,
        &a.qa.head,
        cancel.clone(),
    )?;
    let commits = changes.commits;
    let files = changes.files;
    let diff = changes.diff;
    let verification_node = view
        .artifacts
        .iter()
        .find(|(_, fields)| fields.get("validated_work_ref") == Some(&a.qa.validation))
        .map(|(id, _)| id)
        .ok_or_else(|| anyhow::anyhow!("missing exact verification record for publication"))?;
    let verification = artifacts::read(
        store,
        &format!(
            "{}/results/{execution}/{verification_node}/attempt-1/result.json",
            key.directory()
        ),
    )?;
    anyhow::ensure!(
        format!("{:x}", Sha256::digest(&verification)) == a.qa.validation,
        "verified publication report changed"
    );
    let mut frozen = serde_json::json!({
        "schema_version":1, "project":store.project_id, "task":key.task_intent, "execution":execution,
        "graph":def.graph.digest(),"node":node.node_id, "feature":a.qa.feature,"git_intent":intent,
        "repository_identity":destination.repository_identity,"hosted_repository":destination.hosted_repository,"destination_sha":destination.sha,"commits":commits,"files":files,"publication_diff":format!("{:x}", Sha256::digest(diff.as_bytes())),"branch":branch, "head":a.qa.head, "diff":a.qa.diff_sha256,"plan":a.qa.plan,
        "review":a.qa.review_evidence,"qa":a.report,"reconciliation":spec,"spec_revision":revision.seq
    });
    let proposal = crate::core::implementation::prepare_workflow_proposal(
        store,
        crate::core::implementation::WorkflowProposalInput {
            assignment: &a,
            previously_prepared: view.nodes[&node.node_id] == NodeStatus::Waiting,
            branch: &branch,
            repository: checkout.path(),
            directory: format!(
                "{}/results/{execution}/{}/pr-preparer",
                key.directory(),
                node.node_id
            ),
            diff,
            commits,
            files,
            gates: serde_json::to_string(&frozen)?,
            verification: String::from_utf8(verification)?,
        },
        harness,
        cancel.clone(),
    )?;
    anyhow::ensure!(
        !cancel.load(Ordering::Acquire)
            && dispatch::checked_input(store, key, execution)? == a.input
            && reconciliation::record(store, key, execution, &a, &revision)?
                == super::super::PlanningStage::SpecificationReconciled,
        "publication evidence changed while preparing the proposal"
    );
    frozen["public_body"] = serde_json::Value::String(proposal);
    let bytes = serde_json::to_vec(&frozen)?;
    let subject = format!("{:x}", Sha256::digest(&bytes));
    let path = format!(
        "{}/results/{execution}/{}/publication-input.json",
        key.directory(),
        node.node_id
    );
    match store.atomic_create(&path, &bytes) {
        Ok(()) => {}
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            anyhow::ensure!(
                artifacts::read(store, &path)? == bytes,
                "frozen publication input changed"
            );
        }
        Err(error) => return Err(error.into()),
    }
    if view.nodes[&node.node_id] != NodeStatus::Waiting {
        dispatch::start(store, key, execution, |n| n.node_id == node.node_id)?;
        journal.append(ObservedEvent {
            schema_version: 1,
            execution,
            graph_digest: def.graph.digest().into(),
            sequence: journal.read()?.len() as u64 + 1,
            observed_at: chrono::Utc::now(),
            transition: Transition::PublicationPrepared {
                node: node.node_id.clone(),
                subject: subject.clone(),
                reconciliation: spec.clone(),
            },
        })?;
    } else {
        anyhow::ensure!(
            view.waiting_for.get(&node.node_id) == Some(&subject),
            "publication is waiting on a different scope"
        );
    }
    Ok(super::super::PlanningStage::AwaitingPublication { subject })
}
