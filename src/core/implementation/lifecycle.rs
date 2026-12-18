use super::*;
use crate::artifacts::planning_store::PlanningStore;

mod consolidated_repair_dispatch;
mod flow;
mod pull_request;
mod qa_correction_dispatch;
mod review_result;
mod task_progress;
use consolidated_repair_dispatch::authorized as consolidated_repair_dispatch_authorized;
pub(super) use qa_correction_dispatch::record_failed_workspace as record_failed_qa_correction_workspace;
use qa_correction_dispatch::{QaCorrectionStage, stage as qa_correction_stage};

use pull_request::prepare_and_publish;
#[cfg(test)]
use pull_request::reopen_if_publication_head_changed;
use review_result::{LifecycleReviewResult, persist_lifecycle_review_result};
pub(in crate::core::implementation) use task_progress::{
    record_implementation_finished, resume_saved_corrective_candidate,
};

#[cfg(test)]
pub(crate) fn consolidated_repair_dispatch_authorized_for_test(
    planning_store: &PlanningStore,
    task: &crate::core::lifecycle::TaskRecord,
    state: &Implementation,
    policy_latest_uid: Option<&str>,
    validated_direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
) -> anyhow::Result<bool> {
    consolidated_repair_dispatch_authorized(
        planning_store,
        task,
        state,
        policy_latest_uid,
        validated_direction,
    )
}

#[cfg(test)]
#[path = "lifecycle/tests.rs"]
mod tests;

pub(super) struct LifecycleExecutionContext<'a> {
    pub(super) planning_store: &'a PlanningStore,
    pub(super) state_root: &'a Path,
}

pub(super) use flow::execute;
#[cfg(test)]
use flow::{
    author_correction_budget_blocked, author_correction_selected, correction_publication_mode,
    ensure_direction_candidate_changed, exhausted_author_dispatch_blocked, review_retry_allowed,
};
