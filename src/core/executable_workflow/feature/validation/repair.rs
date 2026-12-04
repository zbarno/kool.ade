//! A failed validation authorizes a bounded repair request only when a project
//! command actually exited unsuccessfully. Recording a request starts no process.
use super::*;
use crate::artifacts::planning_store::StoreError;

mod instructions;
mod worker;
pub(crate) use worker::run as run_worker;

fn failure(checks: &[GateResult]) -> Option<(usize, i32)> {
    let (last, preceding) = checks.split_last()?;
    if !preceding
        .iter()
        .all(|check| check.passed == Some(true) && check.exit_code == Some(0))
        || last.passed != Some(false)
        || last.output_bytes.is_none()
    {
        return None;
    }
    Some((preceding.len(), last.exit_code.filter(|code| *code > 0)?))
}

#[derive(serde::Serialize)]
pub(super) struct Scope<'a> {
    pub(super) task_intent: Uuid,
    pub(super) plan: &'a str,
    pub(super) git_intent: &'a GitIntentV1,
}

pub(crate) fn has_repair_request(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
) -> anyhow::Result<bool> {
    let def = StoredDefinition::load_for_execution(store, key)?;
    let node = def
        .graph
        .nodes()
        .iter()
        .find(|n| n.node_type == NodeType::RepairLoop)
        .ok_or_else(|| anyhow::anyhow!("validation loop is missing"))?;
    let events = WorkflowJournal::open(store, key, execution)?.read()?;
    let view = ExecutionView::replay(&def.graph, execution, &events).map_err(anyhow::Error::msg)?;
    let Some(failed) = view
        .artifacts
        .get(&node.node_id)
        .and_then(|a| a.get("failed_validation_ref"))
    else {
        return Ok(false);
    };
    let n = validation_attempt::number(&events, &node.node_id, Some(failed))?;
    let path = format!(
        "{}/results/{execution}/{}/attempt-{n}/repair-request.json",
        key.directory(),
        node.node_id
    );
    match store.read(path) {
        Ok(_) => Ok(true),
        Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            Ok(false)
        }
        Err(e) => Err(e.into()),
    }
}

pub(super) fn prepare(
    store: &PlanningStore,
    attempt: &str,
    input: &ImplementationInput,
    evidence: &Evidence,
    digest: &str,
    next_attempt: usize,
) -> anyhow::Result<()> {
    let Some((index, code)) = failure(&evidence.checks) else {
        return Ok(());
    };
    let instructions = instructions::prepare(store, input, evidence, digest, index, code)?;
    immutable(
        store,
        &format!("{attempt}/repair-instructions.json"),
        &instructions,
    )?;
    record(
        store,
        attempt,
        Scope {
            task_intent: input.task_intent,
            plan: &input.snapshot.content_hash,
            git_intent: &input.git_intent,
        },
        evidence,
        digest,
        next_attempt,
    )
}

pub(super) fn record(
    store: &PlanningStore,
    attempt: &str,
    scope: Scope<'_>,
    evidence: &Evidence,
    digest: &str,
    next_attempt: usize,
) -> anyhow::Result<()> {
    let Some((index, exit_code)) = failure(&evidence.checks) else {
        // Historical reports can retain a failed verdict without a recorded exit status.
        return Ok(());
    };
    let check = &evidence.checks[index];
    let operation = Uuid::parse_str(&evidence.operation)?;
    let request = serde_json::to_vec(&serde_json::json!({
        "schema_version": 1, "operation": Uuid::new_v5(&operation, digest.as_bytes()),
        "scope": scope, "validation_operation": operation,
        "failed_validation_ref": digest, "failed_head": evidence.head,
        "next_validation_attempt": next_attempt, "command_index": index,
        "exit_code": exit_code, "log_sha256": check.output_sha256,
    }))?;
    let path = format!("{attempt}/repair-request.json");
    immutable(store, &path, &request)
}

fn immutable(store: &PlanningStore, path: &str, bytes: &[u8]) -> anyhow::Result<()> {
    match store.atomic_create(path, bytes) {
        Ok(()) => Ok(()),
        Err(StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            anyhow::ensure!(
                store.read(path)? == bytes,
                "recorded workflow repair request changed"
            );
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repair_requires_a_recorded_command_exit_and_its_log() {
        let mut check: GateResult = serde_json::from_value(serde_json::json!({
            "command":"project-test","passed":false,"output_sha256":"digest","detail":"failed"
        }))
        .unwrap();
        let observed = |check: &GateResult| failure(std::slice::from_ref(check));
        assert_eq!(observed(&check), None);
        check.output_bytes = Some(0);
        assert_eq!(observed(&check), None);
        check.exit_code = Some(19);
        assert_eq!(observed(&check), Some((0, 19)));
        check.passed = None;
        assert_eq!(observed(&check), None);
    }
    #[test]
    fn reopening_a_failed_attempt_preserves_one_exact_repair_request() {
        use crate::artifacts::planning_store::StoreMode;
        let temp = tempfile::tempdir().unwrap();
        let project = Uuid::new_v4();
        let open = || PlanningStore::new(project, temp.path(), StoreMode::ManagedLocal);
        let task = Uuid::new_v4();
        let git = GitIntentV1::approve(
            "root".into(),
            "main".into(),
            "a".repeat(40),
            "main".into(),
            crate::core::git_intent::PublicationModeV1::default(),
            None,
        )
        .unwrap();
        let scope = || Scope {
            task_intent: task,
            plan: "approved-plan",
            git_intent: &git,
        };
        let evidence: Evidence = serde_json::from_value(serde_json::json!({
            "operation":Uuid::new_v4(), "subject":"integrated-work", "head":"b".repeat(40),
            "preparation_error":null, "checks":[{"command":"project-test","passed":false,
            "exit_code":19,"output_sha256":"c".repeat(64),"output_bytes":19,"detail":"failed"}]
        }))
        .unwrap();
        let attempt = "workflows/test/results/validate/attempt-1";
        let path = format!("{attempt}/repair-request.json");
        let write = |digest: &str| record(&open(), attempt, scope(), &evidence, digest, 2);
        let digest = "d".repeat(64);
        write(&digest).unwrap();
        let bytes = open().read(&path).unwrap();
        let request: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(request["failed_validation_ref"], digest);
        assert_eq!(request["next_validation_attempt"], 2);
        assert_eq!(request["exit_code"], 19);
        assert_eq!(
            request["scope"]["git_intent"]["approvalRevision"],
            git.approval_revision
        );
        write(&digest).unwrap();
        assert!(write(&"e".repeat(64)).is_err());
        assert_eq!(open().read(&path).unwrap(), bytes);
    }
}
