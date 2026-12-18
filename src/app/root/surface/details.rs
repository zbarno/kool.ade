use super::*;

mod activity_samples;
mod execution_evidence;
mod lifecycle_pr;
mod lifecycle_spec;
mod lifecycle_ui;
mod planning_board;
mod private_file_grants;
pub(in crate::app::root::surface) mod runtime_capability;
mod runtime_qa_applicability_proposal;
pub(in crate::app::root::surface) mod runtime_qa_scenario_proposal;
pub(super) mod specification_status;
mod target_choices;
mod task_detail;
mod telemetry;

pub(in crate::app::root) fn invalidate_failed_checklist_preview(
    project: &crate::app::session::Project,
    ticket: &str,
    task_uid: &str,
) {
    lifecycle_ui::invalidate_failed_checklist_preview(project, ticket, task_uid);
}
