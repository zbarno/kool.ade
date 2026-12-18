//! Process-local, bounded hints for a validated post-Nextest doc dependency restore.
use super::key::{CargoArtifactKeyV1, canonical_numeric_toolchain};
use super::store::CargoArtifactStore;
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

const MAX_HANDOFFS: usize = 32;
type Handoff = (PathBuf, String, CargoArtifactKeyV1);

fn entries() -> &'static Mutex<VecDeque<Handoff>> {
    static ENTRIES: OnceLock<Mutex<VecDeque<Handoff>>> = OnceLock::new();
    ENTRIES.get_or_init(|| Mutex::new(VecDeque::new()))
}

pub(super) fn register(
    root: &std::path::Path,
    doc: &CargoArtifactKeyV1,
    producer: &CargoArtifactKeyV1,
) {
    let Ok(id) = doc.id() else {
        return;
    };
    let Ok(mut entries) = entries().lock() else {
        return;
    };
    entries.retain(|(entry_root, entry_id, _)| entry_root != root || entry_id != &id);
    entries.push_front((root.to_path_buf(), id, producer.clone()));
    entries.truncate(MAX_HANDOFFS);
}

pub(super) fn lookup(
    root: &std::path::Path,
    doc: &CargoArtifactKeyV1,
) -> Option<CargoArtifactKeyV1> {
    if !is_exact_doc(doc) {
        return None;
    }
    let id = doc.id().ok()?;
    entries()
        .lock()
        .ok()?
        .iter()
        .find(|(entry_root, entry_id, _)| entry_root == root && entry_id == &id)
        .map(|(_, _, producer)| producer.clone())
}

fn is_exact_doc(key: &CargoArtifactKeyV1) -> bool {
    key.mode == crate::execution::contract::ExecutionModeV1::Verification
        && key.command.len() == 1
        && key.command[0] == "cargo +1.98.1 test --locked --doc"
}

impl CargoArtifactKeyV1 {
    pub(super) fn doc_key_after_report(
        &self,
        entries: &[crate::persistence::execution_records::ExecutionWorkspaceEntryV1],
        report: &crate::execution::docker::sandbox::staging::NextestReportObservation,
    ) -> Option<Self> {
        use crate::persistence::execution_records::ExecutionWorkspaceEntryKindV1;
        let mut entries = entries.to_vec();
        let observed = entries
            .iter_mut()
            .find(|entry| entry.relative_path == "target/nextest/default/nextest.xml")?;
        if observed.kind != ExecutionWorkspaceEntryKindV1::File || observed.sha256.is_none() {
            return None;
        }
        observed.sha256 = Some(report.sha256.clone());
        observed.size_bytes = report.size_bytes;
        let mut doc = self.clone();
        let toolchain = self
            .command
            .first()?
            .strip_prefix("cargo +")?
            .strip_suffix(" nextest run --locked --all-targets --no-fail-fast")?;
        if !canonical_numeric_toolchain(toolchain) {
            return None;
        }
        doc.command = vec![format!("cargo +{toolchain} test --locked --doc")];
        doc.nextest_dependency_source_sha256 = None;
        (doc.source_sha256, doc.cargo_inputs_sha256) = super::key::workspace_fingerprints(&entries);
        Some(doc)
    }
}

pub(super) fn publication_is_active(
    backend: &crate::execution::docker::backend::DockerExecutionBackend,
    request: &crate::execution::contract::ExecutionRequestV1,
) -> bool {
    if backend
        .verify_authorization(&request.authorization_generation)
        .is_err()
    {
        return false;
    }
    backend
        .executions
        .lock()
        .ok()
        .and_then(|executions| executions.get(&request.execution_id).cloned())
        .and_then(|execution| {
            execution.lock().ok().map(|state| {
                state
                    .cancellation_requests
                    .load(std::sync::atomic::Ordering::Acquire)
                    == 0
            })
        })
        .unwrap_or(false)
}

pub(super) fn register_after_report(
    producer: &CargoArtifactKeyV1,
    snapshot: &crate::execution::docker::sandbox::WorkspaceSnapshot,
    report: Option<&crate::execution::docker::sandbox::staging::NextestReportObservation>,
) {
    if let Some(report) = report
        && let Some(doc_key) = producer.doc_key_after_report(&snapshot.record_entries(), report)
    {
        register(&CargoArtifactStore::app_default().root, &doc_key, producer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execution::contract::ExecutionModeV1;

    #[test]
    fn handoff_is_process_local_root_scoped_and_doc_only() {
        let mut producer =
            crate::execution::docker::backend::lifecycle::cargo_artifacts::tests::key();
        producer.mode = ExecutionModeV1::Verification;
        producer.command =
            vec!["cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast".into()];
        let mut doc = producer.clone();
        doc.command = vec!["cargo +1.98.1 test --locked --doc".into()];
        let root = PathBuf::from("synthetic-cache-a");
        register(&root, &doc, &producer);
        assert_eq!(
            lookup(&root, &doc).unwrap().id().unwrap(),
            producer.id().unwrap()
        );
        assert!(lookup(std::path::Path::new("synthetic-cache-b"), &doc).is_none());
        doc.command[0] = "cargo +1.98.1 test --locked --all-targets".into();
        assert!(lookup(&root, &doc).is_none());
    }
}
