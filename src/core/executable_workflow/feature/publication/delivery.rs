use super::*;
use crate::core::executable_workflow::PlanningStage;
use crate::core::implementation::{
    PublishedWorkflowPr, WorkflowCheckObservation, WorkflowCheckState, observe_workflow_checks,
    publish_workflow_pr,
};

pub(crate) fn approval_recorded(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
) -> anyhow::Result<bool> {
    let dir = format!("{}/results/{execution}", key.directory());
    Ok(store
        .list_files(dir)?
        .iter()
        .any(|f| f.name.starts_with("pr-authorization-") && f.name.ends_with(".json")))
}

pub(crate) fn deliver(
    store: &PlanningStore,
    code: &Path,
    key: DefinitionKey,
    execution: Uuid,
    preview: &str,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<PlanningStage> {
    let def = StoredDefinition::load_for_execution(store, key)?;
    let graph = &def.graph;
    let journal = WorkflowJournal::open(store, key, execution)?;
    let events = journal.read()?;
    let node = events
        .iter()
        .find_map(|e| match &e.transition {
            Transition::PublicationPrepared { node, subject, .. } if subject == preview => {
                Some(node.clone())
            }
            _ => None,
        })
        .ok_or_else(|| anyhow::anyhow!("prepared publication node is missing"))?;
    let path = format!(
        "{}/results/{execution}/{node}/pull_request_ref.json",
        key.directory()
    );
    let observed = events.iter().find_map(|e| match &e.transition {
        Transition::PullRequestOpened {
            node: id,
            preview: hash,
            result,
            ..
        } if id == &node && hash == preview => Some(result),
        _ => None,
    });
    let record = |transition| -> anyhow::Result<()> {
        journal.append(ObservedEvent {
            schema_version: 1,
            execution,
            graph_digest: graph.digest().into(),
            sequence: journal.read()?.len() as u64 + 1,
            observed_at: chrono::Utc::now(),
            transition,
        })?;
        Ok(())
    };
    let published = if let Some(result) = observed {
        let bytes = artifacts::read(store, &path)?;
        anyhow::ensure!(
            format!("{:x}", Sha256::digest(&bytes)) == *result,
            "observed pull request evidence changed"
        );
        serde_json::from_slice::<PublishedWorkflowPr>(&bytes)?
    } else {
        let result = publish_workflow_pr(store, code, key, execution, preview, cancel.clone())?;
        let bytes = serde_json::to_vec(&result)?;
        match store.atomic_create(&path, &bytes) {
            Ok(()) => {}
            Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::AlreadyExists =>
            {
                anyhow::ensure!(
                    artifacts::read(store, &path)? == bytes,
                    "prior PR observation differs from GitHub"
                );
            }
            Err(error) => return Err(error.into()),
        }
        record(Transition::PullRequestOpened {
            node: node.clone(),
            receipt: result.receipt.clone(),
            preview: preview.into(),
            result: format!("{:x}", Sha256::digest(&bytes)),
        })?;
        result
    };
    let terminal = graph
        .nodes()
        .iter()
        .find(|n| n.node_type == NodeType::Complete)
        .ok_or_else(|| anyhow::anyhow!("implementation workflow has no completion node"))?;
    let view =
        ExecutionView::replay(graph, execution, &journal.read()?).map_err(anyhow::Error::msg)?;
    if !view.completed {
        // Preserve the already observed hosted effect when cancellation races
        // its return, then stop before dispatching the workflow's terminal node.
        anyhow::ensure!(!cancel.load(Ordering::Acquire), "publication was cancelled");
        if let Some(observer) = graph.nodes().iter().find(|n| {
            n.arguments.get("capability").and_then(|v| v.as_str()) == Some("github.observe_checks")
        }) && view.nodes[&observer.node_id] != NodeStatus::Succeeded
        {
            dispatch::start(store, key, execution, |n| n.node_id == observer.node_id)?;
            let digest = view
                .artifacts
                .get(&node)
                .and_then(|outputs| outputs.get("pull_request_ref"))
                .ok_or_else(|| anyhow::anyhow!("recorded pull request evidence is unavailable"))?;
            let path = format!(
                "{}/results/{execution}/{}/hosted_checks_ref.json",
                key.directory(),
                observer.node_id
            );
            let bytes = check_observation(store, code, &published, digest, &path, cancel.clone())?;
            record(Transition::HostedChecksObserved {
                node: observer.node_id.clone(),
                publication: digest.clone(),
                digest: format!("{:x}", Sha256::digest(&bytes)),
            })?;
        }
        if view.nodes[&terminal.node_id] != NodeStatus::Succeeded {
            dispatch::start(store, key, execution, |n| n.node_id == terminal.node_id)?;
            record(Transition::Succeeded {
                node: terminal.node_id.clone(),
            })?;
        }
        record(Transition::Completed)?;
    }
    Ok(PlanningStage::PullRequestOpened { url: published.url })
}

fn check_observation(
    store: &PlanningStore,
    code: &Path,
    published: &PublishedWorkflowPr,
    digest: &str,
    path: &str,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<Vec<u8>> {
    let bytes = match store.read(path) {
        Ok(bytes) => bytes,
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            let snapshot = observe_workflow_checks(published, digest, code, cancel.clone())
                .unwrap_or_else(|_| WorkflowCheckObservation {
                    publication: digest.into(),
                    state: WorkflowCheckState::Unknown,
                    count: 0,
                });
            anyhow::ensure!(
                !cancel.load(Ordering::Acquire),
                "hosted check observation was cancelled"
            );
            let bytes = serde_json::to_vec(&snapshot)?;
            store.atomic_create(path, &bytes)?;
            bytes
        }
        Err(error) => return Err(error.into()),
    };
    let snapshot: WorkflowCheckObservation = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(
        snapshot.publication == digest,
        "hosted checks belong to a different publication"
    );
    Ok(bytes)
}
