use super::*;

impl KooladeApp {
    pub(super) fn advance_plan_readiness(
        &mut self,
        evaluation: crate::core::planning_work::ReadinessEvaluationRequest,
    ) {
        let Screen::Connected(project) = &self.screen else {
            return;
        };
        if let Some(id) = &evaluation.interview_feature {
            if crate::app::root::planner_pass::spec_revision(project, &evaluation.feature_uid)
                .is_ok_and(|rev| rev == evaluation.spec_revision)
            {
                let request = format!(
                    "Reconcile the interview brief for feature {id} with its current assessed specification. Inspect the saved answers and assessment. If the scoped brief is complete, return its workflow brief with ready_for_tasks and the matching Ready change status update. Preserve the plan and acceptance criteria. Record any genuine unresolved question instead. User confirmation, plan selection, publication, and implementation require their own lifecycle actions."
                );
                self.start_turn_for_work(
                    &request,
                    crate::core::workflow::TurnPurpose::Interview,
                    Some(id),
                    Some(evaluation.work_key),
                );
            }
        } else {
            let target =
                crate::app::root::planner_pass::spec_revision(project, &evaluation.feature_uid)
                    .and_then(|current| {
                        if current != evaluation.spec_revision {
                            return Err("the plan changed before assessment".to_owned());
                        }
                        crate::app::root::clarification::for_snapshot(
                            project,
                            &evaluation.feature_uid,
                            &current,
                            true,
                        )
                    });
            match target {
                Ok(Some((uid, revision))) => self.start_clarification_planner(&uid, revision),
                Ok(None) => {}
                Err(error) => self
                    .toasts
                    .warning(format!("Could not assess the plan: {error}")),
            }
        }
    }
}
