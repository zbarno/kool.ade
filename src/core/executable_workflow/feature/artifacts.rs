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
                Transition::IntegrationReviewed {
                    node: n,
                    digest: hash,
                    ..
                } if n == node && hash == digest => Some("review_result"),
                Transition::ValidationChecked {
                    node: n,
                    digest: hash,
                    ..
                } if n == node && hash == digest => Some("validation_result"),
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
        let file = if matches!(output, "validation_result" | "review_result") {
            "attempt-1/result.json".to_owned()
        } else {
            format!("{output}.json")
        };
        let path = format!("{}/results/{execution}/{node}/{file}", key.directory());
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
        if output == "review_result" {
            let mut lines = vec![format!(
                "Independent review of integrated revision {}",
                field("head")?
            )];
            lines.push(format!("Review session {}", field("reviewer_session")?));
            for finding in body["verdict"]["findings"].as_array().into_iter().flatten() {
                if let Some(summary) = finding["proposed_correction"].as_str() {
                    lines.push(summary.to_owned());
                }
            }
            return Ok(lines.join("\n"));
        }
        if output == "validation_result" {
            let mut lines = vec![format!("Integrated revision {}", field("head")?)];
            if let Some(reason) = body["preparation_error"].as_str() {
                lines.push(reason.to_owned());
            }
            for (index, gate) in body["checks"]
                .as_array()
                .ok_or_else(|| anyhow::anyhow!("missing recorded project checks"))?
                .iter()
                .enumerate()
            {
                let status = if gate["passed"].as_bool() == Some(true) {
                    "Passed"
                } else {
                    "Failed"
                };
                lines.push(format!(
                    "{status} · {}",
                    gate["command"].as_str().unwrap_or_default()
                ));
                if let Some(detail) = gate["detail"].as_str().filter(|s| !s.is_empty()) {
                    lines.push(detail.to_owned());
                }
                if let Some(bytes) = gate["output_bytes"].as_u64() {
                    let attempt = path
                        .strip_suffix("/result.json")
                        .expect("validation result path");
                    let hash = gate["output_sha256"]
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("missing validation output digest"))?;
                    let log = verified_log_path(store, attempt, index, hash, bytes)?;
                    lines.push(format!("Command log: {}", log.display()));
                }
            }
            return Ok(lines.join("\n"));
        }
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

pub(super) fn verified_log_path(
    store: &PlanningStore,
    attempt: &str,
    index: usize,
    hash: &str,
    bytes: u64,
) -> anyhow::Result<std::path::PathBuf> {
    let path = store.resolve(std::path::Path::new(&format!(
        "{attempt}/check-{}.log",
        index + 1
    )))?;
    let meta = std::fs::symlink_metadata(&path)?;
    anyhow::ensure!(
        meta.is_file() && meta.len() == bytes,
        "recorded command output length changed"
    );
    let mut file = std::fs::File::open(&path)?.take(bytes.saturating_add(1));
    let mut digest = Sha256::new();
    std::io::copy(&mut file, &mut digest)?;
    anyhow::ensure!(
        format!("{:x}", digest.finalize()) == hash,
        "recorded command output changed"
    );
    Ok(path)
}
