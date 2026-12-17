use crate::{
    app::session::Project,
    core::planning_work::{WorkKind, WorkStatus},
};
#[cfg(test)]
#[path = "failure/tests.rs"]
mod tests;

pub(crate) fn mark_repair_failed(project: &mut Project, ticket: &str, reason: &str) {
    let Some(context) = project
        .implementation_states
        .get(ticket)
        .and_then(|state| state.manager_repair_context.clone())
    else {
        return;
    };
    let work_ids = std::iter::once(context.work_id.as_str())
        .chain(
            context
                .code_review_findings
                .iter()
                .map(|finding| finding.work_id.as_str()),
        )
        .collect::<Vec<_>>();
    let mut found = false;
    for work in project.planning_work.iter_mut().filter(|work| {
        work.kind
            == if context.is_runtime_qa() {
                WorkKind::QaFindingDisposition
            } else {
                WorkKind::CodeReviewDisposition
            }
            && work.parent_uid.as_deref() == Some(context.task_uid.as_str())
            && work_ids.contains(&work.uid.as_str())
    }) {
        found = true;
        work.status = WorkStatus::NeedsAttention;
        work.detail.push_str(&format!(
            "\n\nThe scoped repair worker stopped before producing a fresh independent review: {reason}"
        ));
    }
    if !found {
        return;
    }
    if let Err(error) = project.save_planning_work() {
        project.activity.pending.push(format!(
            "The scoped repair worker stopped for task {ticket}, but its board attention state could not be saved: {error}"
        ));
    }
}
