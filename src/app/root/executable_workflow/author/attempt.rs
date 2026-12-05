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

pub(super) fn contract_diagnostic(
    graph: &PlannedGraph,
    implementation: bool,
) -> WorkflowDiagnosticCode {
    if implementation
        && !graph.nodes().iter().any(|node| {
            node.node_type == crate::core::executable_workflow::NodeType::Activity
                && node
                    .arguments
                    .get("capability")
                    .and_then(serde_json::Value::as_str)
                    == Some("qa.execute_required")
        })
    {
        WorkflowDiagnosticCode::MissingRequiredQa
    } else {
        WorkflowDiagnosticCode::PhaseContract
    }
}

/// A previously claimed retry must receive the original prompt. Older attempts
/// saved a text diagnostic only, so they retain that representation on recovery.
pub(super) fn repair_diagnostic(
    store: &PlanningStore,
    path: &str,
    attempt: u8,
    code: WorkflowDiagnosticCode,
    message: &str,
) -> anyhow::Result<Option<WorkflowRepairDiagnostic>> {
    let record = format!("{path}/repair-diagnostic.json");
    match store.read(&record) {
        Ok(bytes) => {
            let recorded: WorkflowRepairDiagnostic = serde_json::from_slice(&bytes)?;
            anyhow::ensure!(
                recorded.attempt == attempt,
                "workflow diagnostic attempt changed"
            );
            return Ok(Some(recorded));
        }
        Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    match store.read(format!("{path}/diagnostic.txt")) {
        Ok(_) => Ok(None),
        Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            let diagnostic = WorkflowRepairDiagnostic {
                attempt,
                code,
                message: if code == WorkflowDiagnosticCode::MissingRequiredQa {
                    "Add the qa.execute_required activity after independent review and pass its evidence to specification reconciliation and publication.".into()
                } else {
                    message.to_owned()
                },
            };
            preserve(store, &record, &serde_json::to_vec(&diagnostic)?)?;
            Ok(Some(diagnostic))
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
                if matches!(
                    attempt.operation,
                    crate::core::executable_workflow::usage::ProviderOperation::Revise { .. }
                ) {
                    "workflow_revision"
                } else {
                    "workflow_generation"
                },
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claimed_repairs_keep_their_original_diagnostic_representation() {
        let dir = tempfile::tempdir().unwrap();
        let store = PlanningStore::new(
            Uuid::new_v4(),
            dir.path(),
            crate::artifacts::planning_store::StoreMode::ManagedLocal,
        );
        let code = WorkflowDiagnosticCode::MissingRequiredQa;
        let record = |path, msg| repair_diagnostic(&store, path, 1, code, msg).unwrap();
        preserve(&store, "legacy/diagnostic.txt", b"old diagnostic").unwrap();
        assert!(record("legacy", "old diagnostic").is_none());
        let first = record("current", "type mismatch").unwrap();
        assert_eq!(first.code, code);
        assert_eq!(first.attempt, 1);
        preserve(&store, "current/diagnostic.txt", b"type mismatch").unwrap();
        assert_eq!(record("current", "type mismatch"), Some(first));
    }
}
