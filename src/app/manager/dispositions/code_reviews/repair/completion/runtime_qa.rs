use super::*;

pub(super) fn finish(
    project: &mut Project,
    ticket: &str,
    context: &crate::core::implementation::ManagerRepairContextV1,
) {
    let lifecycle = LifecycleStore::new(&project.state.planning_store);
    let current = lifecycle.load_task(&context.task_uid).ok();
    let review_is_current = current.as_ref().is_some_and(|task| {
        task.phase == TaskPhase::AwaitingRuntimeQa
            && task.reviewed_code_head_sha.as_deref()
                == project
                    .implementation_states
                    .get(ticket)
                    .and_then(|state| state.verified_head.as_deref())
            && task.reviewed_code_head_sha.as_deref() != Some(context.reviewed_head_sha.as_str())
    });
    let Some(index) = project.planning_work.iter().position(|work| {
        work.uid == context.work_id
            && work.kind == WorkKind::QaFindingDisposition
            && work.parent_uid.as_deref() == Some(context.task_uid.as_str())
    }) else {
        project.activity.pending.push(format!(
            "Fresh code review completed for task {ticket}, but its Runtime QA repair record {} is missing.",
            context.work_id
        ));
        return;
    };
    if !review_is_current {
        project.planning_work[index].status = WorkStatus::NeedsAttention;
        project.planning_work[index].detail.push_str(
            "\n\nThe changed head did not reach the fresh-review-passed Runtime QA phase; Manager must re-evaluate the current task state.",
        );
        let _ = project.save_planning_work();
        return;
    }
    project.planning_work[index].status = WorkStatus::InReview;
    project.planning_work[index].detail.push_str(
        "\n\nFresh independent code review passed on the changed head. The repair remains unresolved until a new Runtime QA report passes.",
    );
    if let Err(error) = project.save_planning_work() {
        project.activity.pending.push(format!(
            "Fresh code review passed for Runtime QA repair {}, but its board state could not be saved: {error}",
            context.work_id
        ));
    }
}
