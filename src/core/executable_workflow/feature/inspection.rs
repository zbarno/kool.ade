use super::*;
use crate::{
    artifacts::planning_store::StoreError,
    core::repository_knowledge::{
        ProfileRequest, RepositoryKnowledgeProfileV1, scan_approved_profile,
    },
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Inspection {
    schema_version: u32,
    project: Uuid,
    definition: DefinitionKey,
    execution: Uuid,
    node: String,
    graph: String,
    git_intent_revision: String,
    profile: RepositoryKnowledgeProfileV1,
}

impl Assignment {
    pub(super) fn inspect(
        &self,
        graph: &str,
        node: &Node,
        cancel: &AtomicBool,
    ) -> anyhow::Result<String> {
        let path = self.result_path(&node.node_id);
        let load = || self.read_output(&node.node_id);
        let bytes = match load() {
            Ok(bytes) => bytes,
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                anyhow::ensure!(!cancel.load(Ordering::Acquire), "inspection cancelled");
                let profile = scan_approved_profile(
                    ProfileRequest {
                        repository_id: &self.intent.repository_id,
                        source_ref: &self.intent.source_ref,
                        code_root: &self.repo,
                        planning_store: &self.store,
                        repositories: &self.repositories,
                        now_unix_ms: chrono::Utc::now().timestamp_millis() as u64,
                    },
                    &self.intent,
                )
                .map_err(anyhow::Error::msg)?;
                profile.validate().map_err(anyhow::Error::msg)?;
                let bytes = serde_json::to_vec(&Inspection {
                    schema_version: 1,
                    project: self.store.project_id,
                    definition: self.key,
                    execution: self.execution,
                    node: node.node_id.clone(),
                    graph: graph.into(),
                    git_intent_revision: self.intent.approval_revision.clone(),
                    profile,
                })?;
                anyhow::ensure!(
                    bytes.len() <= super::artifacts::MAX_BYTES,
                    "inspection result exceeds limit"
                );
                anyhow::ensure!(!cancel.load(Ordering::Acquire), "inspection cancelled");
                match self.store.atomic_create(&path, &bytes) {
                    Ok(()) => bytes,
                    Err(StoreError::Io { source, .. })
                        if source.kind() == std::io::ErrorKind::AlreadyExists =>
                    {
                        load()?
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            Err(error) => return Err(error),
        };
        let result: Inspection = serde_json::from_slice(&bytes)?;
        anyhow::ensure!(
            result.schema_version == 1
                && result.project == self.store.project_id
                && result.definition == self.key
                && result.execution == self.execution
                && result.node == node.node_id
                && result.graph == graph
                && result.git_intent_revision == self.intent.approval_revision
                && result.profile.key.repository_id == self.intent.repository_id
                && result.profile.key.commit_sha == self.intent.source_sha,
            "inspection artifact differs from its assigned context"
        );
        result.profile.validate().map_err(anyhow::Error::msg)?;
        Ok(format!("{:x}", Sha256::digest(&bytes)))
    }
}

pub(super) fn prompt_evidence(bytes: &[u8]) -> anyhow::Result<String> {
    let item: Inspection = serde_json::from_slice(bytes)?;
    item.profile.validate().map_err(anyhow::Error::msg)?;
    // The provider receives selected repository evidence as task data. The
    // complete profile stays in the private store at the recorded digest.
    let profile = item.profile;
    Ok(serde_json::to_string(&serde_json::json!({
        "source_sha":profile.key.commit_sha,"languages":profile.languages,
        "manifests":profile.manifests.iter().take(8).map(|m| &m.path).collect::<Vec<_>>(),
        "files_read":profile.scan.files_read,"truncated":profile.scan.truncated
    }))?)
}

pub(super) fn summary(bytes: &[u8]) -> anyhow::Result<String> {
    let result = serde_json::from_slice::<Inspection>(bytes)?;
    let profile = result.profile;
    profile.validate().map_err(anyhow::Error::msg)?;
    Ok(format!(
        "{} at {}\nCommit {}\n{} files read.\n{}",
        profile.key.repository_id,
        profile.key.source_ref,
        profile.key.commit_sha,
        profile.scan.files_read,
        profile.languages.join(", ")
    ))
}
