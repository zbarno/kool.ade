//! Original user intent captured when a generated plan acquires its native Feature identity.
use crate::artifacts::planning_store::{PlanningStore, StoreError};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TaskGoal {
    schema_version: u16,
    project: Uuid,
    task_intent: Uuid,
    feature_uid: Uuid,
    original_goal: String,
}

fn path(uid: Uuid) -> String {
    format!("state/lifecycle_task_goals/{uid}.json")
}

pub(crate) fn prepare(
    store: &PlanningStore,
    task_intent: Uuid,
    feature_uid: &str,
    original_goal: &str,
) -> anyhow::Result<(String, Vec<u8>)> {
    let feature_uid = Uuid::parse_str(feature_uid)?;
    anyhow::ensure!(
        !task_intent.is_nil() && !original_goal.trim().is_empty(),
        "missing original task intent"
    );
    anyhow::ensure!(
        load(store, &feature_uid.to_string())
            .map_err(anyhow::Error::msg)?
            .is_none(),
        "Feature already has a task intent"
    );
    let record = TaskGoal {
        schema_version: 1,
        project: store.project_id,
        task_intent,
        feature_uid,
        original_goal: original_goal.into(),
    };
    Ok((path(feature_uid), serde_json::to_vec(&record)?))
}

pub(super) fn load(store: &PlanningStore, uid: &str) -> Result<Option<(String, String)>, String> {
    Ok(record(store, uid)?.map(|record| {
        (
            format!("task_intent:{}#original_goal", record.task_intent),
            record.original_goal,
        )
    }))
}

pub(crate) fn workflow_task_intent(
    store: &PlanningStore,
    uid: &str,
) -> Result<Option<Uuid>, String> {
    Ok(record(store, uid)?.map(|record| record.task_intent))
}

fn record(store: &PlanningStore, uid: &str) -> Result<Option<TaskGoal>, String> {
    let uid = Uuid::parse_str(uid).map_err(|e| e.to_string())?;
    let bytes = match store.read(path(uid)) {
        Ok(bytes) => bytes,
        Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => return Err(error.to_string()),
    };
    let record: TaskGoal = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if record.schema_version != 1
        || record.project != store.project_id
        || record.feature_uid != uid
        || record.task_intent.is_nil()
        || record.original_goal.trim().is_empty()
    {
        return Err("invalid native plan task intent binding".into());
    }
    Ok(Some(record))
}
