use crate::{
    core::{
        executable_workflow::{PlanningStage, SourceFile},
        planning_work::Work,
    },
    persistence::cancelled_work::planning_id,
    ui::planning_board::ViewModel,
};

/// The original planning card may be Done while its implementation is paused.
pub(super) fn unfinished_implementation(work: &Work, board: &ViewModel) -> bool {
    work.feature_id.is_some()
        && work.planning_workflow.as_ref().is_some_and(|binding| {
            binding.stage.phase() == SourceFile::Implementation
                && !matches!(binding.stage, PlanningStage::PullRequestOpened { .. })
        })
        && !board.cancelled.contains(&planning_id(&work.uid))
        && !board.can_archive_task_intent(work)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{
        executable_workflow::PlanningBinding,
        planning_work::{WorkKind, WorkStatus},
    };

    #[test]
    fn done_planning_card_can_cancel_its_unfinished_implementation() {
        let mut work = Work::new("".into(), "Synthetic request".into(), "".into(), "".into());
        work.kind = WorkKind::Feature;
        work.status = WorkStatus::Done;
        work.feature_id = Some("synthetic-feature".into());
        work.task_intent_uid = Some(work.uid.clone());
        let mut binding = PlanningBinding {
            approved_planning_run: None,
            pending_planning_run: None,
            prior_feature_uids: Default::default(),
            implementation_migration: None,
            pending_implementation_migration: None,
            git_intent_revision: None,
            template: crate::core::executable_workflow::PlanningTemplate::Feature,
            execution: uuid::Uuid::new_v4(),
            stage: PlanningStage::Decomposing,
        };
        work.planning_workflow = Some(binding.clone());
        let mut board = ViewModel::default();
        assert!(unfinished_implementation(&work, &board));

        board.cancelled.insert(planning_id(&work.uid));
        assert!(!unfinished_implementation(&work, &board));
        board.cancelled.clear();

        binding.stage = PlanningStage::PullRequestOpened {
            url: "https://example.invalid/pull/1".into(),
        };
        work.planning_workflow = Some(binding);
        assert!(!unfinished_implementation(&work, &board));
    }
}
