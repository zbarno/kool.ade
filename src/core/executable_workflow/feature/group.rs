//! Native child dispatch requires an active task group and a slot in this execution.
mod attempt;
pub(crate) use attempt::PrerequisiteBase;
mod expansion;
#[cfg(target_os = "linux")]
mod integration;
pub(crate) use expansion::reviewed_dependencies;
pub use expansion::{GroupMember, members};
#[cfg(target_os = "linux")]
pub(crate) use integration::integrate;
mod recovery;
pub(crate) use recovery::observe_remote_recovery;
pub(crate) use recovery::resolve_remote_failure;
#[cfg(test)]
pub(crate) use recovery::tests::support as recovery_test_support;
mod slot;
use super::*;
use crate::artifacts::task_docs::TaskMetadata;
use crate::core::lifecycle::{LifecycleStore, plan_snapshot};
use sha2::{Digest, Sha256};
pub(crate) use slot::ChildSlot;
use std::{fs, io, path::Path};

#[cfg(target_os = "linux")]
pub(crate) fn start(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
) -> anyhow::Result<()> {
    super::dispatch::start(store, key, execution, |n| {
        n.node_type == NodeType::TaskGroup
    })?;
    expansion::record(store, key, execution)
}

pub(crate) fn claim(
    store: &PlanningStore,
    planning_uid: Option<&str>,
    metadata: Option<&TaskMetadata>,
    ticket: &str,
) -> anyhow::Result<Option<ChildSlot>> {
    let Some(uid) = planning_uid else {
        return Ok(None);
    };
    let lifecycle = LifecycleStore::new(store);
    let task = lifecycle.task_for_planning_item(uid)?;
    let owner = match &task {
        Some(task) => plan_snapshot::workflow_task_intent(store, &task.feature_uid)
            .map_err(anyhow::Error::msg)?,
        None => None,
    };
    let Some(owner) = owner else {
        if let Some(meta) = metadata
            && let Some(root) = &meta.task_intent_uid
        {
            let work = crate::core::planning_work::load(store)?
                .into_iter()
                .find(|w| w.uid == *root);
            anyhow::ensure!(
                !work.is_some_and(|w| w.planning_workflow.is_some()),
                "graph-owned task lacks its lifecycle assignment"
            );
        }
        return Ok(None);
    };
    ensure_parent_current(store, owner)?;
    let task = task.expect("workflow ownership requires a native task");
    let cancelled = crate::persistence::cancelled_work::load(store)?;
    anyhow::ensure!(
        !crate::persistence::cancelled_work::workflow_child_is_cancelled(
            &cancelled,
            uid,
            &task.task_uid,
        ),
        "workflow child was cancelled"
    );
    let meta = metadata.ok_or_else(|| anyhow::anyhow!("missing workflow task metadata"))?;
    let root = crate::core::planning_work::load_one(store, owner)?;
    let binding = root
        .planning_workflow
        .ok_or_else(|| anyhow::anyhow!("missing parent workflow"))?;
    let (key, _) = binding.phase_run(owner, SourceFile::Implementation);
    let definition = StoredDefinition::load_for_execution(store, key)?;
    let graph = &definition.graph;
    // Serialize the orphan check with ChildStarted/ChildFinished appends. A
    // fresh local claim cannot mistake an ownerless Running attempt for work
    // that is safe to dispatch again.
    let _child_events = lock_children(store, key, binding.execution)?;
    let events = WorkflowJournal::open(store, key, binding.execution)?.read()?;
    let view =
        ExecutionView::replay(graph, binding.execution, &events).map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        view.control.allows_dispatch(),
        "workflow child dispatch is suspended"
    );
    let node = graph
        .nodes()
        .iter()
        .find(|n| {
            n.node_type == NodeType::TaskGroup && view.nodes[&n.node_id] == NodeStatus::Running
        })
        .ok_or_else(|| {
            anyhow::anyhow!("implementation task group has not authorized child execution")
        })?;
    let input = implementation_input(store, key, binding.execution)?;
    let producer = node.arguments["task_source"]["node"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing task graph producer"))?;
    let digest = view
        .artifacts
        .get(producer)
        .and_then(|m| m.get("task_graph_ref"))
        .ok_or_else(|| anyhow::anyhow!("missing recorded task graph"))?;
    anyhow::ensure!(
        view.expanded_groups.get(&node.node_id) == Some(digest),
        "task group has not expanded this batch"
    );
    let directory = format!(
        "{}/results/{}/{}",
        key.directory(),
        binding.execution,
        producer
    );
    let bytes = artifacts::read(store, &format!("{directory}/task_graph_ref.json"))?;
    anyhow::ensure!(
        format!("{:x}", Sha256::digest(&bytes)) == *digest,
        "task graph evidence changed"
    );
    let record: serde_json::Value = serde_json::from_slice(&bytes)?;
    let member = &record["tasks"][&task.task_uid];
    let intent = meta
        .git_intent
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("missing child Git intent"))?;
    intent.validate()?;
    let expected = match &meta.parent_task_uid {
        Some(parent) => input.git_intent.inherited_by(parent.clone())?,
        None => input.git_intent,
    };
    let content_hash = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(
            1_u16,
            &input.snapshot.content_hash,
            ticket
        ))?)
    );
    anyhow::ensure!(
        task.approved_plan_sha256 == input.snapshot.content_hash
            && task.feature_uid == input.snapshot.feature_uid
            && meta.task_intent_uid.as_deref() == Some(&owner.to_string())
            && intent == &expected
            && member["git_intent"] == intent.approval_revision
            && member["planning_uid"] == uid
            && member["spec"] == content_hash
            && task.task_spec_sha256.as_ref() == Some(&content_hash),
        "child differs from its approved task graph or assigned Git intent"
    );
    anyhow::ensure!(
        member["dependencies"] == serde_json::to_value(&task.dependency_task_uids)?
            && task.dependency_task_uids.len() == meta.dependency_uids.len(),
        "child prerequisites differ from the approved task graph"
    );
    let mut prerequisites = std::collections::BTreeMap::new();
    for (dependency, planning_uid) in task.dependency_task_uids.iter().zip(&meta.dependency_uids) {
        anyhow::ensure!(
            record["tasks"][dependency]["planning_uid"] == planning_uid.as_str(),
            "prerequisite planning identity differs from the approved task graph"
        );
        let uid = Uuid::parse_str(dependency)?;
        let Some(head) = slot::verified_head(&view, &node.node_id, uid) else {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "workflow prerequisite is awaiting a verified head",
            )
            .into());
        };
        prerequisites.insert(uid, head.to_owned());
    }
    if let Some(attempt) = view
        .child_attempts
        .get(&(node.node_id.clone(), Uuid::parse_str(&task.task_uid)?))
    {
        match &attempt.state {
            crate::core::executable_workflow::ChildState::Running => {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    format!(
                        "child attempt {} is still fenced after current approval, prerequisite, cancellation, and journal checks; inspect its exact claim and worker record, then require authenticated prelaunch evidence before retrying; ambiguous or legacy attempts remain fenced",
                        attempt.attempt
                    ),
                )
                .into());
            }
            crate::core::executable_workflow::ChildState::RemoteRecovery { .. } => {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    format!(
                        "child attempt {} has unresolved worker recovery and remains fenced",
                        attempt.attempt
                    ),
                )
                .into());
            }
            _ => {}
        }
    }
    let limit = node.arguments["max_parallel"]
        .as_u64()
        .filter(|n| (1..=3).contains(n))
        .ok_or_else(|| anyhow::anyhow!("invalid task group concurrency bound"))?;
    for slot in 0..limit {
        let path = store.resolve(Path::new(&format!(
            "{directory}/group-{}-slot-{slot}.lock",
            node.node_id
        )))?;
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => {
                return Ok(Some(ChildSlot {
                    task: Uuid::parse_str(&task.task_uid)?,
                    planning_uid: uid.to_owned(),
                    _lock: file,
                    prerequisites,
                    store: store.clone(),
                    key,
                    execution: binding.execution,
                    node: node.node_id.clone(),
                    plan: input.snapshot.content_hash,
                }));
            }
            Err(fs::TryLockError::WouldBlock) => continue,
            Err(fs::TryLockError::Error(error)) => return Err(error.into()),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::WouldBlock,
        "workflow task group is at its parallel limit",
    )
    .into())
}

fn lock_children(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
) -> anyhow::Result<fs::File> {
    let lock_path = store.resolve(Path::new(&format!(
        "{}/executions/{}-child-events.lock",
        key.directory(),
        execution
    )))?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    lock.lock()?;
    Ok(lock)
}

fn ensure_parent_current(store: &PlanningStore, owner: Uuid) -> anyhow::Result<()> {
    anyhow::ensure!(
        !crate::persistence::cancelled_work::load(store)?.contains(
            &crate::persistence::cancelled_work::planning_id(&owner.to_string())
        ),
        "parent workflow was cancelled"
    );
    Ok(())
}
