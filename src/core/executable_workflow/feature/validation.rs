//! Execute the validation recipe against the recorded integrated Git revision.
use super::*;
use crate::core::implementation::{GateResult, ValidationContext};
use crate::execution::{
    errors::{ExecutionError, ExecutionErrorKind},
    session::AuthorizationGenerationVerifier,
};
use sha2::{Digest, Sha256};
use std::{path::Path, sync::Arc};

#[derive(Debug)]
struct Fence {
    store: PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    node: String,
    plan: String,
    input: String,
    operation: String,
    cancel: Arc<AtomicBool>,
}

impl AuthorizationGenerationVerifier for Fence {
    fn generation(&self) -> String {
        self.operation.clone()
    }

    fn verify(&self, generation: &str) -> Result<(), ExecutionError> {
        let check = || -> anyhow::Result<()> {
            anyhow::ensure!(
                generation == self.operation && !self.cancel.load(Ordering::Acquire),
                "validation was cancelled or superseded"
            );
            let input = implementation_input(&self.store, self.key, self.execution)?;
            anyhow::ensure!(
                input.snapshot.content_hash == self.plan,
                "plan approval changed"
            );
            let definition = StoredDefinition::load_for_execution(&self.store, self.key)?;
            let events = WorkflowJournal::open(&self.store, self.key, self.execution)?.read()?;
            let view = ExecutionView::replay(&definition.graph, self.execution, &events)
                .map_err(anyhow::Error::msg)?;
            anyhow::ensure!(
                view.nodes[&self.node] == NodeStatus::Running
                    && view
                        .artifacts
                        .values()
                        .any(|fields| fields.get("merged_work_ref") == Some(&self.input)),
                "integrated validation is no longer authorized"
            );
            Ok(())
        };
        check().map_err(|e| {
            ExecutionError::new(ExecutionErrorKind::PolicyDenied, e.to_string(), false)
        })
    }
}

#[derive(serde::Deserialize, serde::Serialize)]
struct Evidence {
    operation: String,
    subject: String,
    head: String,
    checks: Vec<GateResult>,
    preparation_error: Option<String>,
}

impl Evidence {
    fn verdict(&self) -> anyhow::Result<bool> {
        for check in &self.checks {
            anyhow::ensure!(
                check.passed.is_some(),
                "Validation outcome is unknown for {}. Reconcile operation {} before retrying. {}",
                check.command,
                self.operation,
                check.detail
            );
        }
        Ok(self.preparation_error.is_none()
            && !self.checks.is_empty()
            && self.checks.iter().all(|check| check.passed == Some(true)))
    }
}

pub(crate) fn run(
    store: &PlanningStore,
    code: &Path,
    key: DefinitionKey,
    execution: Uuid,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<bool> {
    let def = StoredDefinition::load_for_execution(store, key)?;
    let graph = &def.graph;
    let node = graph
        .nodes()
        .iter()
        .find(|n| n.node_type == NodeType::RepairLoop)
        .ok_or_else(|| anyhow::anyhow!("validation recipe is missing"))?;
    let id = &node.node_id;
    let journal = WorkflowJournal::open(store, key, execution)?;
    let read = || -> anyhow::Result<ExecutionView> {
        ExecutionView::replay(graph, execution, &journal.read()?).map_err(anyhow::Error::msg)
    };
    let lock_path = store.resolve(Path::new(&format!(
        "{}/executions/{execution}-validation.lock",
        key.directory()
    )))?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path)?;
    lock.lock()?;
    let view = read()?;
    let recorded = match view.nodes[id] {
        NodeStatus::Succeeded => Some("validated_work_ref"),
        NodeStatus::Waiting
            if view
                .artifacts
                .get(id)
                .is_some_and(|fields| fields.contains_key("unknown_validation_ref")) =>
        {
            Some("unknown_validation_ref")
        }
        NodeStatus::Waiting => Some("failed_validation_ref"),
        _ => None,
    };
    let input = if recorded.is_some() {
        implementation_input(store, key, execution)?
    } else {
        dispatch::start(store, key, execution, |n| {
            n.node_type == NodeType::RepairLoop
        })?
    };
    let producer = node.arguments["subject"]["node"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("validation subject missing"))?;
    let subject = &view.artifacts[producer]["merged_work_ref"];
    let directory = format!("{}/results/{execution}", key.directory());
    let source = artifacts::read(
        store,
        &format!("{directory}/{producer}/merged_work_ref.json"),
    )?;
    anyhow::ensure!(
        format!("{:x}", Sha256::digest(&source)) == *subject,
        "integrated evidence changed"
    );
    let merged: serde_json::Value = serde_json::from_slice(&source)?;
    let head = merged["commit"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing integrated commit"))?;
    let intent = serde_json::to_vec(&(
        1_u16,
        execution,
        graph.digest(),
        id,
        1_u8,
        subject,
        head,
        &input.git_intent.approval_revision,
    ))?;
    let operation = Uuid::new_v5(&execution, &intent).to_string();
    let attempt = format!("{directory}/{id}/attempt-1");
    let result_path = format!("{attempt}/result.json");
    if let Some(output) = recorded {
        let bytes = artifacts::read(store, &result_path)?;
        anyhow::ensure!(
            store.read(format!("{attempt}/intent.json"))? == intent
                && view.artifacts[id][output] == format!("{:x}", Sha256::digest(&bytes)),
            "recorded validation evidence differs from its dispatch or result"
        );
        let result: Evidence = serde_json::from_slice(&bytes)?;
        verify_logs(store, &attempt, &result)?;
        let verdict = result.verdict();
        anyhow::ensure!(
            matches!(
                (output, &verdict),
                ("validated_work_ref", Ok(true))
                    | ("failed_validation_ref", Ok(false))
                    | ("unknown_validation_ref", Err(_))
            ),
            "recorded validation verdict differs from its evidence"
        );
        return verdict;
    }
    let fence = Arc::new(Fence {
        store: store.clone(),
        key,
        execution,
        node: id.clone(),
        plan: input.snapshot.content_hash.clone(),
        input: subject.clone(),
        operation: operation.clone(),
        cancel: cancel.clone(),
    });
    fence.verify(&operation)?;
    let bytes = match store.atomic_create(format!("{attempt}/intent.json"), &intent) {
        Ok(()) => {
            let result = crate::core::implementation::validate_integration(ValidationContext {
                store,
                code,
                task: key.task_intent,
                execution,
                intent: &input.git_intent,
                attempt_dir: &attempt,
                head,
                cancel,
                fence: fence.clone(),
            });
            let (checks, preparation_error) = match result {
                Ok(checks) => (checks, None),
                Err(e) => (
                    Vec::new(),
                    Some(format!("{e:#}").chars().take(2048).collect()),
                ),
            };
            let bytes = serde_json::to_vec(&Evidence {
                operation: operation.clone(),
                subject: subject.clone(),
                head: head.to_owned(),
                checks,
                preparation_error,
            })?;
            store.atomic_create(&result_path, &bytes)?;
            bytes
        }
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            anyhow::ensure!(
                store.read(format!("{attempt}/intent.json"))? == intent,
                "validation attempt identity changed"
            );
            artifacts::read(store,&result_path).map_err(|_|anyhow::anyhow!("a validation dispatch was recorded without its result; reconcile the attempt before retrying"))?
        }
        Err(error) => return Err(error.into()),
    };
    fence.verify(&operation)?;
    let result: Evidence = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(
        result.operation == operation && result.subject == *subject && result.head == head,
        "validation result belongs to another revision"
    );
    verify_logs(store, &attempt, &result)?;
    let verdict = result.verdict();
    let digest = format!("{:x}", Sha256::digest(&bytes));
    journal.append(ObservedEvent {
        schema_version: 1,
        execution,
        graph_digest: graph.digest().to_owned(),
        sequence: journal.read()?.len() as u64 + 1,
        observed_at: chrono::Utc::now(),
        transition: match &verdict {
            Ok(passed) => Transition::ValidationChecked {
                node: id.clone(),
                subject: subject.clone(),
                digest,
                passed: *passed,
            },
            Err(_) => Transition::ValidationOutcomeUnknown {
                node: id.clone(),
                subject: subject.clone(),
                digest,
            },
        },
    })?;
    verdict
}

fn verify_logs(store: &PlanningStore, attempt: &str, result: &Evidence) -> anyhow::Result<()> {
    for (index, check) in result.checks.iter().enumerate() {
        if let Some(bytes) = check.output_bytes {
            artifacts::verified_log_path(store, attempt, index, &check.output_sha256, bytes)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persisted_uncertain_check_requires_reconciliation_before_a_verdict() {
        let mut record = serde_json::json!({
            "operation":"operation-1","subject":"input","head":"revision",
            "checks":[{"command":"cargo test","passed":null,"output_sha256":"output","detail":"worker disconnected"}],
            "preparation_error":null
        });
        let verdict = |value| serde_json::from_value::<Evidence>(value).unwrap().verdict();
        assert!(
            verdict(record.clone())
                .unwrap_err()
                .to_string()
                .contains("Reconcile operation operation-1")
        );
        for passed in [false, true] {
            record["checks"][0]["passed"] = passed.into();
            assert_eq!(verdict(record.clone()).unwrap(), passed);
        }
    }
}
