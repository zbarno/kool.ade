//! Observe a complete native batch. Status on a board card is only a wakeup.
mod reuse;
#[cfg(target_os = "linux")]
pub(in crate::core::executable_workflow) use reuse::qualify_reuse;

use super::*;
use crate::{
    artifacts::{planning_store::StoreError, task_docs},
    core::state::PlannerState,
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub fn observe(state: &PlannerState, key: DefinitionKey, execution: Uuid) -> anyhow::Result<()> {
    let store = &state.planning_store;
    let input = implementation_input(store, key, execution)?;
    let snapshot = &input.snapshot;
    let definition = StoredDefinition::load_for_execution(store, key)?;
    let graph = &definition.graph;
    let node = graph
        .nodes()
        .iter()
        .find(|n| {
            n.arguments.get("capability").and_then(|v| v.as_str())
                == Some("implementation.decompose")
        })
        .ok_or_else(|| anyhow::anyhow!("missing decomposition node"))?;
    let journal = WorkflowJournal::open(store, key, execution)?;
    let events = journal.read()?;
    let path = format!(
        "{}/results/{execution}/{}/task_graph_ref.json",
        key.directory(),
        node.node_id
    );
    if let Some(digest) = events.iter().find_map(|e| match &e.transition {
        Transition::TaskGraphProduced { node: id, digest } if id == &node.node_id => Some(digest),
        _ => None,
    }) {
        anyhow::ensure!(
            &format!("{:x}", Sha256::digest(store.read(path)?)) == digest,
            "recorded task graph changed"
        );
        return Ok(());
    }
    let (_, markdown) = state
        .active_features
        .iter()
        .find(|(id, _)| id == &snapshot.feature_id)
        .ok_or_else(|| anyhow::anyhow!("generated Feature is missing"))?;
    let publication = published_input(state, snapshot, markdown)?
        .ok_or_else(|| anyhow::anyhow!("missing published Feature"))?;
    let lifecycle = LifecycleStore::new(store);
    let goal = lifecycle.load_feature(&snapshot.feature_uid)?;
    anyhow::ensure!(
        accepts_task_batch(&goal, snapshot),
        "native lifecycle has not accepted this task graph"
    );
    let workflow = crate::artifacts::task_docs::load_workflow(store)?;
    let mut batches = workflow.task_batches.iter().filter(|b| {
        b.identity.as_ref().and_then(|i| i.parent_uid.as_ref()) == Some(&snapshot.feature_uid)
    });
    let batch = batches
        .next()
        .ok_or_else(|| anyhow::anyhow!("missing native task batch"))?;
    anyhow::ensure!(
        batches.next().is_none()
            && (1..=256).contains(&batch.count)
            && batch.count == goal.task_uids.len(),
        "incomplete or ambiguous task batch"
    );
    let batch_uid = &batch.identity.as_ref().unwrap().uid;
    let mut documents = BTreeMap::new();
    for doc in task_docs::load_board(store, &workflow) {
        if let Some(meta) = &doc.metadata
            && &meta.batch_uid == batch_uid
        {
            anyhow::ensure!(
                documents.insert(meta.uid.clone(), doc).is_none(),
                "duplicate task document"
            );
        }
    }
    anyhow::ensure!(
        documents.len() == batch.count,
        "task documents disagree with the batch"
    );
    let records = goal
        .task_uids
        .iter()
        .map(|uid| lifecycle.load_task(uid))
        .collect::<Result<Vec<_>, _>>()?;
    let planning_ids = records
        .iter()
        .map(|task| (task.task_uid.as_str(), task.planning_item_uid.as_deref()))
        .collect::<BTreeMap<_, _>>();
    let task_intent = key.task_intent.to_string();
    let mut tasks = BTreeMap::new();
    for (uid, task) in goal.task_uids.iter().zip(&records) {
        task.validate().map_err(anyhow::Error::msg)?;
        let doc = task
            .planning_item_uid
            .as_ref()
            .and_then(|id| documents.remove(id))
            .ok_or_else(|| anyhow::anyhow!("task document identity mismatch"))?;
        let meta = doc.metadata.as_ref().unwrap();
        meta.validate(doc.identity.as_ref())?;
        let expected_intent = match &meta.parent_task_uid {
            Some(uid) => input.git_intent.inherited_by(uid.clone())?,
            None => input.git_intent.clone(),
        };
        let text_hash = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(
                1_u16,
                &snapshot.content_hash,
                task_docs::visible_content(&doc.text)
            ))?)
        );
        let document_id = |id: &String| {
            planning_ids
                .get(id.as_str())
                .copied()
                .flatten()
                .ok_or_else(|| anyhow::anyhow!("task edge leaves the current batch"))
        };
        let dependencies = task
            .dependency_task_uids
            .iter()
            .map(document_id)
            .collect::<anyhow::Result<Vec<_>>>()?;
        let parent = task.parent_task_uid.as_ref().map(document_id).transpose()?;
        anyhow::ensure!(
            task.task_uid == *uid
                && task.feature_uid == snapshot.feature_uid
                && task.approved_plan_sha256 == snapshot.content_hash
                && task.task_spec_sha256.as_ref() == Some(&text_hash)
                && meta.task_intent_uid.as_deref() == Some(task_intent.as_str())
                && meta.git_intent.as_ref() == Some(&expected_intent)
                && dependencies == meta.dependency_uids
                && parent == meta.parent_task_uid.as_deref()
                && task
                    .subtask_uids
                    .iter()
                    .all(|id| planning_ids.contains_key(id.as_str())),
            "task identity, content, dependencies or Git intent disagrees with the approved batch"
        );
        tasks.insert(uid,serde_json::json!({
            "title":doc.title, "planning_uid":meta.uid, "spec":text_hash, "parent":task.parent_task_uid,
            "dependencies":task.dependency_task_uids, "children":task.subtask_uids,
            "requirements":task.approved_requirement_ids, "git_intent":expected_intent.approval_revision
        }));
    }
    let mut receipt = serde_json::json!({
        "schema_version":1, "project":store.project_id, "key":key, "execution":execution,
        "graph":graph.digest(), "snapshot":snapshot.uid, "plan":snapshot.content_hash, "batch":batch_uid,
        "published":publication.pin, "published_sha256":publication.content_sha256, "tasks":tasks
    });
    let legacy = serde_json::to_vec(&receipt)?;
    let approved_input = reuse::approved_input_sha256(store, key, &input)?;
    let repository = reuse::sha256(&serde_json::to_vec(&(&input.git_intent, &publication.pin))?);
    receipt["input_sha256"] = serde_json::json!(approved_input);
    receipt["repository_sha256"] = serde_json::json!(repository);
    receipt["policy_sha256"] = serde_json::json!(reuse::policy_sha256());
    if let Some(mapping) = reuse::prior_result(store, key, &definition, &node.node_id, &receipt)? {
        receipt["reused_from"] = mapping;
    }
    let mut bytes = serde_json::to_vec(&receipt)?;
    match store.atomic_create(&path, &bytes) {
        Ok(()) => {}
        Err(StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            let existing = store.read(path)?;
            anyhow::ensure!(
                existing == bytes || (receipt["reused_from"].is_null() && existing == legacy),
                "task graph evidence changed"
            );
            bytes = existing;
        }
        Err(err) => return Err(err.into()),
    }
    journal.append(ObservedEvent {
        schema_version: 1,
        execution,
        graph_digest: graph.digest().into(),
        sequence: events.len() as u64 + 1,
        observed_at: chrono::Utc::now(),
        transition: Transition::TaskGraphProduced {
            node: node.node_id.clone(),
            digest: format!("{:x}", Sha256::digest(bytes)),
        },
    })?;
    Ok(())
}
