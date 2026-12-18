//! Durable, operator-local lifecycle records for container executions.
//!
//! Records live in private application storage outside project clones and
//! source repositories so a restart can reconcile executions without
//! publishing runtime metadata.

mod journal;
mod owner;
mod pre_command_evidence;
mod record;
mod retention;
mod store;
mod validation_cache;

#[cfg(test)]
#[path = "execution_records/tests.rs"]
mod tests;

#[cfg(test)]
pub(crate) use journal::load_events_with_root as load_events_at;
pub use journal::{append_event, journal_cursor, load_events};
pub(crate) use owner::{
    ExecutionTaskLock, owner_instance_id_at, try_task_guard, unfinished_for_owner_at,
};
pub use owner::{owner_instance_id, try_task_lock, unfinished_for_owner};
pub(crate) use pre_command_evidence::load_for_pre_command_failure;
pub use record::{
    DockerResourceUsageV1, ExecutionArtifactV1, ExecutionCleanupStateV1, ExecutionPhaseTimingsV1,
    ExecutionRecordStateV1, ExecutionRecordV1, ExecutionWorkspaceEntryKindV1,
    ExecutionWorkspaceEntryV1,
};
#[cfg(test)]
pub(crate) use store::save_at;
pub(crate) use store::save_with_held_task_lock;
pub use store::{latest_for_task, latest_for_task_display, load, save};
