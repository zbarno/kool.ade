use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub struct DraftInput {
    pub operation: String,
    pub input_sha256: String,
    pub evidence: String,
    pub attempt: super::super::usage::ProviderAttempt,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    schema_version: u32,
    graph: String,
    execution: Uuid,
    definition: DefinitionKey,
    node: String,
    operation: String,
    git_intent_revision: String,
    input_sha256: String,
    markdown: String,
}

impl Assignment {
    pub(super) fn draft(
        &self,
        graph: &str,
        node: &Node,
        view: &ExecutionView,
        cancel: &AtomicBool,
        generate: impl FnOnce(DraftInput) -> anyhow::Result<String>,
    ) -> anyhow::Result<String> {
        let operation = node.arguments["operation"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("missing agent operation"))?;
        let field = match operation {
            "specification.generate" => "context",
            "planning.generate" => "specification",
            _ => anyhow::bail!("unknown draft operation"),
        };
        let producer = node.arguments["inputs"][field]["node"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("missing artifact producer"))?;
        let input_hash = view
            .artifacts
            .get(producer)
            .and_then(|m| m.get("artifact_ref"))
            .ok_or_else(|| anyhow::anyhow!("input has no recorded artifact"))?;
        let input = self.read_output(producer)?;
        anyhow::ensure!(
            format!("{:x}", Sha256::digest(&input)) == *input_hash,
            "recorded input artifact changed"
        );
        let bytes = match self.read_output(&node.node_id) {
            Ok(bytes) => bytes,
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                let evidence = if operation == "planning.generate" {
                    serde_json::from_slice::<Draft>(&input)?.markdown
                } else {
                    inspection::prompt_evidence(&input)?
                };
                let attempt = super::super::usage::ProviderAttempt {
                    definition: self.key,
                    execution: self.execution,
                    operation: super::super::usage::ProviderOperation::Draft {
                        node: node.node_id.clone(),
                    },
                };
                let markdown = generate(DraftInput {
                    operation: operation.into(),
                    input_sha256: input_hash.clone(),
                    evidence,
                    attempt,
                })?;
                anyhow::ensure!(!cancel.load(Ordering::Acquire), "generation cancelled");
                anyhow::ensure!(
                    !markdown.trim().is_empty() && markdown.len() <= 32 * 1024,
                    "invalid draft size"
                );
                let bytes = serde_json::to_vec(&Draft {
                    schema_version: 1,
                    graph: graph.into(),
                    definition: self.key,
                    execution: self.execution,
                    node: node.node_id.clone(),
                    operation: operation.into(),
                    git_intent_revision: self.intent.approval_revision.clone(),
                    input_sha256: input_hash.clone(),
                    markdown,
                })?;
                self.store
                    .atomic_create(self.result_path(&node.node_id), &bytes)?;
                bytes
            }
            Err(error) => return Err(error),
        };
        let draft: Draft = serde_json::from_slice(&bytes)?;
        anyhow::ensure!(
            draft.schema_version == 1
                && draft.graph == graph
                && draft.execution == self.execution
                && draft.definition == self.key
                && draft.node == node.node_id
                && draft.operation == operation
                && draft.git_intent_revision == self.intent.approval_revision
                && draft.input_sha256 == *input_hash
                && !draft.markdown.trim().is_empty()
                && draft.markdown.len() <= 32 * 1024,
            "draft does not match the current workflow input"
        );
        Ok(format!("{:x}", Sha256::digest(&bytes)))
    }
}

pub(super) fn markdown(bytes: &[u8]) -> anyhow::Result<String> {
    Ok(serde_json::from_slice::<Draft>(bytes)?.markdown)
}
