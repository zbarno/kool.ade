//! Durable cancellation tombstones keyed by stable planning or task identity.
use std::collections::BTreeSet;

use crate::artifacts::planning_store::{PlanningStore, StoreError};

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Store {
    schema_version: u32,
    ids: BTreeSet<String>,
}

pub fn load(store: &PlanningStore) -> anyhow::Result<BTreeSet<String>> {
    let bytes = match store.read(crate::artifacts::planning_store::paths::CANCELLED_WORK) {
        Ok(bytes) => bytes,
        Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            return Ok(BTreeSet::new());
        }
        Err(error) => return Err(error.into()),
    };
    let store: Store = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(
        store.schema_version == 1,
        "Unsupported cancelled-work schema"
    );
    Ok(store.ids)
}

pub fn save_expected(
    store: &PlanningStore,
    ids: &BTreeSet<String>,
    expected_revision: &str,
) -> anyhow::Result<String> {
    let bytes = serde_json::to_vec_pretty(&Store {
        schema_version: 1,
        ids: ids.clone(),
    })?;
    let (_, revision) = store.transaction_with_revision(
        &[(
            crate::artifacts::planning_store::paths::CANCELLED_WORK.to_owned(),
            bytes,
        )],
        Some(expected_revision),
    )?;
    Ok(revision)
}

pub fn planning_id(uid: &str) -> String {
    format!("planning:{uid}")
}

pub(crate) fn planning_work_is_cancelled(
    ids: &BTreeSet<String>,
    work: &crate::core::planning_work::Work,
) -> bool {
    ids.contains(&planning_id(&work.uid))
        || work
            .task_intent_root_uid()
            .is_some_and(|uid| ids.contains(&planning_id(uid)))
}

pub fn task_id(doc: &crate::artifacts::task_docs::TaskDocument) -> String {
    doc.identity
        .as_ref()
        .map(|identity| task_id_for_uid(&identity.uid))
        .unwrap_or_else(|| format!("task-path:{}", doc.path))
}

pub fn task_id_for_uid(uid: &str) -> String {
    format!("task:{uid}")
}

pub(crate) fn workflow_child_is_cancelled(
    ids: &BTreeSet<String>,
    planning_uid: &str,
    task_uid: &str,
) -> bool {
    ids.contains(&planning_id(planning_uid))
        || ids.contains(&task_id_for_uid(planning_uid))
        || ids.contains(&task_id_for_uid(task_uid))
}
