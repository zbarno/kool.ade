use super::*;
use sha2::{Digest, Sha256};
use std::io::Read;

pub(super) const MAX_BYTES: usize = 2 * 1024 * 1024;

fn path(key: DefinitionKey, execution: Uuid, node: &str) -> String {
    format!(
        "{}/results/{execution}/{node}/artifact_ref.json",
        key.directory()
    )
}

pub(super) fn read(store: &PlanningStore, path: &str) -> anyhow::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(store.resolve(std::path::Path::new(path))?)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= MAX_BYTES, "workflow artifact exceeds limit");
    Ok(bytes)
}

impl Assignment {
    pub(super) fn result_path(&self, node: &str) -> String {
        path(self.key, self.execution, node)
    }
    pub(super) fn read_output(&self, node: &str) -> anyhow::Result<Vec<u8>> {
        read(&self.store, &self.result_path(node))
    }
}

pub fn read_presentation(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    node: &str,
    digest: &str,
) -> anyhow::Result<String> {
    let definition = StoredDefinition::load(store, key)?;
    let producer = definition
        .graph
        .nodes()
        .iter()
        .find(|n| n.node_id == node)
        .ok_or_else(|| anyhow::anyhow!("unknown planning node"))?;
    let events = WorkflowJournal::open(store, key, execution)?.read()?;
    if key.phase == SourceFile::Implementation {
        let output = events
            .iter()
            .find_map(|e| match &e.transition {
                Transition::GroupIntegrated {
                    node: n,
                    digest: hash,
                    ..
                } if n == node && hash == digest => Some("merged_work_ref"),
                Transition::WorkspacePrepared {
                    node: n,
                    digest: hash,
                } if n == node && hash == digest => Some("workspace_ref"),
                Transition::TaskGraphProduced {
                    node: n,
                    digest: hash,
                } if n == node && hash == digest => Some("task_graph_ref"),
                _ => None,
            })
            .ok_or_else(|| {
                anyhow::anyhow!("implementation output is not recorded for this node")
            })?;
        let path = format!(
            "{}/results/{execution}/{node}/{output}.json",
            key.directory()
        );
        let bytes = read(store, &path)?;
        anyhow::ensure!(
            format!("{:x}", Sha256::digest(&bytes)) == digest,
            "recorded implementation evidence changed"
        );
        let body: serde_json::Value = serde_json::from_slice(&bytes)?;
        let field = |name: &str| {
            body[name]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing implementation evidence field"))
        };
        if output == "merged_work_ref" {
            return Ok(format!(
                "Reviewed integration commit {}\nApproved base {}",
                field("commit")?,
                field("base")?
            ));
        }
        if output == "task_graph_ref" {
            let count = body["tasks"]
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("missing task graph"))?
                .len();
            return Ok(format!(
                "Task batch {}\nTasks {}\nApproved plan {}",
                field("batch")?,
                count,
                field("plan")?
            ));
        }
        return Ok(format!(
            "Workspace {}\nBranch {}\nStarting commit {}\nApproved plan {}",
            field("allocation")?,
            field("branch")?,
            field("source_sha")?,
            field("plan")?
        ));
    }
    anyhow::ensure!(events.iter().any(|e|matches!(&e.transition,Transition::ArtifactProduced{node:n,output,digest:hash} if n==node && output=="artifact_ref" && hash==digest)),"output is not recorded for this node");
    let bytes = read(store, &path(key, execution, node))?;
    anyhow::ensure!(
        format!("{:x}", Sha256::digest(&bytes)) == digest,
        "recorded output changed"
    );
    match producer.node_type {
        NodeType::Activity => inspection::summary(&bytes),
        NodeType::Agent => draft::markdown(&bytes),
        _ => anyhow::bail!("no view for this artifact type"),
    }
}
