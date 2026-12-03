use super::*;
use crate::artifacts::planning_store::StoreError;
use sha2::{Digest, Sha256};

pub(super) fn preserve(store: &PlanningStore, path: &str, bytes: &[u8]) -> anyhow::Result<()> {
    match store.atomic_create(path, bytes) {
        Ok(()) => Ok(()),
        Err(StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            anyhow::ensure!(
                store.read(path)? == bytes,
                "recorded workflow generation artifact changed"
            );
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

impl Assignment {
    pub(super) fn invoke_attempt(
        &self,
        attempt: &crate::core::executable_workflow::usage::ProviderAttempt,
        harness: &dyn AiHarness,
        rendered: &RenderedPrompt,
        cancelled: &Arc<AtomicBool>,
    ) -> anyhow::Result<String> {
        let path = attempt.directory();
        let claim = format!("{path}/invocation.json");
        let identity = serde_json::json!({"schema_version":2,"execution":self.execution,"definition":self.key,
            "source_sha":self.workspace.source_sha,"manifest":rendered.manifest,
            "user_sha256":format!("{:x}", Sha256::digest(rendered.user.as_bytes())),
            "system_sha256":format!("{:x}", Sha256::digest(rendered.system.as_bytes()))});
        let marker = serde_json::json!({"identity":identity,"started_at":chrono::Utc::now()});
        match self
            .store
            .atomic_create(&claim, &serde_json::to_vec(&marker)?)
        {
            Ok(()) => super::super::provider::invoke(
                super::super::provider::ProviderCall {
                    store: &self.store,
                    repo: &self.repo,
                    workspace: &self.workspace,
                    cancel: cancelled,
                },
                harness,
                rendered,
                attempt,
                "workflow_generation",
            ),
            Err(StoreError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::AlreadyExists =>
            {
                let prior: serde_json::Value = serde_json::from_slice(&self.store.read(&claim)?)?;
                anyhow::ensure!(
                    prior.get("identity") == Some(&identity),
                    "workflow generation claim doesn't match the current assignment"
                );
                let response = self.store.read(format!("{path}/response.txt")).map_err(|err| anyhow::anyhow!("could not recover the previously claimed workflow author response: {err}"))?;
                anyhow::ensure!(
                    response.len() <= 1024 * 1024,
                    "workflow response exceeds limit"
                );
                Ok(String::from_utf8(response)?)
            }
            Err(error) => Err(error.into()),
        }
    }
}
