//! Native task graph results can be carried across an approved revision.
use super::*;
use crate::core::executable_workflow::revisions::{diff, migration};
use serde_json::{Value, json};
#[cfg(target_os = "linux")]
use {
    crate::core::{
        executable_workflow::revisions::migration::TaskGraphReuse,
        published_specs::{PublishedSpecReader, feature_document_path},
    },
    std::path::Path,
};

#[cfg(target_os = "linux")]
pub(in crate::core::executable_workflow) fn qualify_reuse(
    store: &PlanningStore,
    repo: &Path,
    (key, execution): (DefinitionKey, Uuid),
    prior: &StoredDefinition,
    replacement: &StoredDefinition,
    input: &ImplementationInput,
) -> anyhow::Result<Option<TaskGraphReuse>> {
    let changes = diff::compare(prior, replacement);
    let events = WorkflowJournal::open(store, key, execution)?.read()?;
    let Some((node, digest)) = events.iter().find_map(|event| match &event.transition {
        Transition::TaskGraphProduced { node, digest }
            if !changes.affected_prior_nodes.contains(node) =>
        {
            Some((node, digest))
        }
        _ => None,
    }) else {
        return Ok(None);
    };
    let receipt = read_prior_receipt(store, key, execution, node, digest)?;
    let input_sha256 = approved_input_sha256(store, key, input)?;
    let policy_sha256 = policy_sha256();
    if receipt["graph"] != prior.graph.digest()
        || receipt["input_sha256"] != input_sha256
        || receipt["policy_sha256"] != policy_sha256
    {
        return Ok(None);
    }
    let reader = PublishedSpecReader::for_primary_repository(repo)?;
    let pin = reader.pin()?;
    let repository_sha256 = sha256(&serde_json::to_vec(&(&input.git_intent, &pin))?);
    if receipt["repository_sha256"] != repository_sha256 || receipt["published"] != json!(pin) {
        return Ok(None);
    }
    let Some(document) =
        reader.read_optional(&pin, &feature_document_path(&input.snapshot.feature_uid))?
    else {
        return Ok(None);
    };
    if receipt["published_sha256"] != document.content_sha256 {
        return Ok(None);
    }
    Ok(Some(TaskGraphReuse {
        node: node.clone(),
        artifact_sha256: digest.clone(),
        input_sha256,
        repository_sha256,
        policy_sha256,
    }))
}

pub(super) fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn approved_input_sha256(
    store: &PlanningStore,
    key: DefinitionKey,
    input: &ImplementationInput,
) -> anyhow::Result<String> {
    let bytes = super::super::super::artifacts::read(
        store,
        &format!("{}/approved-input.json", key.directory()),
    )?;
    anyhow::ensure!(
        bytes == serde_json::to_vec(input)?,
        "approved task graph input changed"
    );
    Ok(sha256(&bytes))
}

pub(super) fn policy_sha256() -> String {
    let sources: &[&[u8]] = &[
        include_bytes!("reuse.rs"),
        include_bytes!("../batch.rs"),
        include_bytes!("../../decomposition.rs"),
        include_bytes!("../../../graph/contract.rs"),
        include_bytes!("../../../graph/contract/implementation.rs"),
        include_bytes!("../../../graph/properties.rs"),
    ];
    let mut policy = Sha256::new();
    for source in sources {
        policy.update((source.len() as u64).to_be_bytes());
        policy.update(source);
    }
    format!("{:x}", policy.finalize())
}

pub(super) fn prior_result(
    store: &PlanningStore,
    key: DefinitionKey,
    current: &StoredDefinition,
    node: &str,
    receipt: &Value,
) -> anyhow::Result<Option<Value>> {
    let execution: Uuid = serde_json::from_value(receipt["execution"].clone())?;
    let root = crate::core::planning_work::load_one(store, key.task_intent)?;
    let binding = root
        .planning_workflow
        .ok_or_else(|| anyhow::anyhow!("task graph assignment is unavailable"))?;
    anyhow::ensure!(
        binding.phase_run(key.task_intent, SourceFile::Implementation) == (key, execution),
        "task graph assignment changed"
    );
    let Some(migration) = binding.implementation_migration else {
        return Ok(None);
    };
    let prior_key = DefinitionKey {
        version: migration.predecessor.version,
        ..key
    };
    let prior_execution = migration.predecessor.execution;
    let prior = StoredDefinition::load(store, prior_key)?;
    let changes = diff::compare(&prior, current);
    if changes.affected_prior_nodes.contains(node) {
        return Ok(None);
    }
    let events = WorkflowJournal::open(store, prior_key, prior_execution)?.read()?;
    let Some(digest) = events.iter().find_map(|event| match &event.transition {
        Transition::TaskGraphProduced { node: id, digest } if id == node => Some(digest),
        _ => None,
    }) else {
        return Ok(None);
    };
    let mut prior_receipt = read_prior_receipt(store, prior_key, prior_execution, node, digest)?;
    let prior_input = super::super::super::artifacts::read(
        store,
        &format!("{}/approved-input.json", prior_key.directory()),
    )?;
    if prior_receipt["graph"] != prior.graph.digest()
        || receipt["input_sha256"] != sha256(&prior_input)
        || !same_result(&mut prior_receipt, receipt)
    {
        return Ok(None);
    }
    let Some(mapping) = events
        .last()
        .map(|event| migration::verify_supersession(store, prior_key, event, false))
        .transpose()?
        .flatten()
        .and_then(|proposal| proposal.task_graph_reuse)
    else {
        return Ok(None);
    };
    if mapping.node != node
        || &mapping.artifact_sha256 != digest
        || receipt["input_sha256"] != mapping.input_sha256
        || receipt["repository_sha256"] != mapping.repository_sha256
        || receipt["policy_sha256"] != mapping.policy_sha256
    {
        return Ok(None);
    }
    Ok(Some(json!({
        "definition": prior_key,
        "execution": prior_execution,
        "node": node,
        "artifact_sha256": digest,
        "migration_sha256": migration.proposal_sha256,
    })))
}

fn read_prior_receipt(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    node: &str,
    digest: &str,
) -> anyhow::Result<Value> {
    let bytes = super::super::super::artifacts::read(
        store,
        &format!(
            "{}/results/{execution}/{node}/task_graph_ref.json",
            key.directory()
        ),
    )?;
    anyhow::ensure!(
        sha256(&bytes) == digest,
        "predecessor task graph disagrees with its journal"
    );
    let receipt: Value = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(
        receipt["key"] == json!(key) && receipt["execution"] == json!(execution),
        "predecessor task graph contains a different execution identity"
    );
    Ok(receipt)
}

fn same_result(prior: &mut Value, current: &Value) -> bool {
    let mut current = current.clone();
    let (Some(prior), Some(current)) = (prior.as_object_mut(), current.as_object_mut()) else {
        return false;
    };
    for field in ["key", "execution", "graph", "reused_from"] {
        prior.remove(field);
        current.remove(field);
    }
    ["input_sha256", "repository_sha256", "policy_sha256"]
        .iter()
        .all(|field| {
            prior
                .get(*field)
                .and_then(Value::as_str)
                .is_some_and(crate::core::executable_workflow::replay::digest)
        })
        && prior == current
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_graph_reuse_requires_exact_result_input_repository_and_policy() {
        let prior = json!({
            "key": 1, "execution": "previous", "graph": "previous graph",
            "tasks": {"task": "recorded requirement"},
            "input_sha256": sha256(b"plan"),
            "repository_sha256": sha256(b"repository and commits"),
            "policy_sha256": sha256(b"policy"),
            "reused_from": {"execution": "original"},
        });
        let mut current = prior.clone();
        current["key"] = json!(2);
        current["execution"] = json!("replacement");
        current["graph"] = json!("replacement graph");
        assert!(same_result(&mut prior.clone(), &current));

        for field in [
            "tasks",
            "input_sha256",
            "repository_sha256",
            "policy_sha256",
        ] {
            let mut changed = current.clone();
            changed[field] = json!(sha256(b"changed"));
            assert!(!same_result(&mut prior.clone(), &changed), "{field}");
        }
        current.as_object_mut().unwrap().remove("policy_sha256");
        assert!(!same_result(&mut current.clone(), &current));
    }
}
