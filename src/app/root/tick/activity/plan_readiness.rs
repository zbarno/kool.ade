use super::*;

impl KooladeApp {
    pub(super) fn advance_plan_readiness(
        &mut self,
        evaluation: crate::core::planning_work::ReadinessEvaluationRequest,
    ) {
        let Screen::Connected(project) = &mut self.screen else {
            return;
        };
        if project
            .planning_work
            .iter()
            .filter(|work| {
                work.parent_uid.is_none()
                    && work.kind.starts_task_intent()
                    && work.feature_uid.as_deref() == Some(evaluation.feature_uid.as_str())
            })
            .count()
            > 1
        {
            self.toasts.warning("Plan readiness is paused because multiple TaskIntent roots claim this feature. Resolve ownership on the canonical plan card first.");
            return;
        }
        if let Some(id) = &evaluation.interview_feature {
            if crate::app::root::planner_pass::spec_revision(project, &evaluation.feature_uid)
                .is_ok_and(|rev| rev == evaluation.spec_revision)
            {
                let request = format!(
                    "Reconcile the interview brief for feature {id} with its current assessed specification. Inspect the saved answers and assessment. If the scoped brief is complete, return its workflow brief with ready_for_tasks and the matching Ready change status update. Preserve the plan and acceptance criteria. Record any genuine unresolved question instead. User confirmation, plan selection, publication, and implementation require their own lifecycle actions."
                );
                let Some(card) = project
                    .planning_work
                    .iter()
                    .find(|w| w.key == evaluation.work_key)
                else {
                    return;
                };
                let harness = crate::app::root::configured_harness_for_project_task(
                    &mut self.task_harness,
                    Some(card.kind.harness_route_category()),
                    &project.state.harness_routes.routes,
                    &card.routing_overrides,
                );
                match crate::app::root::plan_confirmation_sync::prepare_interview(
                    project,
                    &evaluation.work_key,
                    harness.capability_refresh_binding(),
                    harness.route_blocker(),
                ) {
                    Ok(true) => {}
                    Ok(false) => return,
                    Err(error) => {
                        self.toasts.warning(error);
                        return;
                    }
                }
                self.start_turn_for_work_using(
                    &request,
                    crate::core::workflow::TurnPurpose::Interview,
                    Some(id),
                    Some(evaluation.work_key),
                    Some(harness),
                );
            }
        } else {
            let Some(card) = project
                .planning_work
                .iter()
                .find(|card| card.key == evaluation.work_key)
            else {
                return;
            };
            let harness = crate::app::root::configured_harness_for_project_task(
                &mut self.task_harness,
                Some(card.kind.harness_route_category()),
                &project.state.harness_routes.routes,
                &card.routing_overrides,
            );
            match crate::app::root::plan_confirmation_sync::prepare_readiness(
                project,
                &evaluation.work_key,
                harness.capability_refresh_binding(),
                harness.route_blocker(),
            ) {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) => {
                    self.toasts.warning(error);
                    return;
                }
            }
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
                Ok(Some((uid, revision))) => self.start_clarification_planner(
                    &uid,
                    revision,
                    crate::app::root::planner_pass::PassMode::ReadinessAssessment,
                    Some(harness),
                    Some(evaluation.work_key),
                ),
                Ok(None) => {}
                Err(error) => self
                    .toasts
                    .warning(format!("Could not assess the plan: {error}")),
            }
        }
    }
}

/// Only a newly completed probe may replay an interview held before dispatch.
/// Reconciliation already removes the binding when the snapshot or cause changes.
pub(super) fn refreshed_interview(
    project: &mut crate::app::session::Project,
) -> Option<crate::core::planning_work::ReadinessEvaluationRequest> {
    if project.activity.pending_planning_work
        || project
            .activity
            .interview_refresh_checked
            .is_some_and(|last| last.elapsed() < std::time::Duration::from_secs(2))
    {
        return None;
    }
    project.activity.interview_refresh_checked = Some(std::time::Instant::now());
    let mut waiting = project
        .planning_work
        .iter()
        .filter_map(|card| {
            if project.task_turns.contains_key(&card.key)
                || project.active_planning_work.as_ref() == Some(&card.key)
                || crate::persistence::cancelled_work::planning_work_is_cancelled(
                    &project.cancelled_work,
                    card,
                )
            {
                return None;
            }
            let payload = card.plan_confirmation.as_ref()?;
            Some((card, payload, payload.interview_refresh.as_ref()?))
        })
        .peekable();
    waiting.peek()?;
    let settings = crate::persistence::harness_settings::load().0;
    waiting.find_map(|(card, payload, route)| {
        let observation = settings.discovered.get(&route.provider_id)?;
        if observation.checked_at_unix_ms <= route.observed_at_unix_ms {
            return None;
        }
        Some(crate::core::planning_work::ReadinessEvaluationRequest {
            interview_feature: Some(card.feature_id.clone()?),
            work_key: card.key.clone(),
            feature_uid: payload.feature_uid.clone(),
            spec_revision: payload.snapshot_spec_revision.clone(),
        })
    })
}

pub(super) fn refreshed_readiness(
    project: &mut crate::app::session::Project,
) -> Option<crate::core::planning_work::ReadinessEvaluationRequest> {
    if project.activity.pending_planning_work
        || project
            .activity
            .readiness_refresh_checked
            .is_some_and(|last| last.elapsed() < std::time::Duration::from_secs(2))
    {
        return None;
    }
    project.activity.readiness_refresh_checked = Some(std::time::Instant::now());
    let settings = crate::persistence::harness_settings::load().0;
    project.planning_work.iter().find_map(|card| {
        if project.task_turns.contains_key(&card.key)
            || project.active_planning_work.as_ref() == Some(&card.key)
            || crate::persistence::cancelled_work::planning_work_is_cancelled(
                &project.cancelled_work,
                card,
            )
        {
            return None;
        }
        let payload = card.plan_confirmation.as_ref()?;
        let route = payload.readiness_refresh.as_ref()?;
        let retry_key = (
            card.key.clone(),
            payload.feature_uid.clone(),
            payload.snapshot_spec_revision.clone(),
        );
        if project
            .activity
            .failed_readiness_retries
            .contains(&retry_key)
        {
            return None;
        }
        if !matches!(
            payload.cause,
            Some(
                crate::core::planning_work::PlanNotReadyCause::AssessmentNeeded
                    | crate::core::planning_work::PlanNotReadyCause::RequirementsOutstanding
            )
        ) || card.feature_uid.as_deref() != Some(payload.feature_uid.as_str())
            || payload.evaluation_prompted_for.as_deref()
                != Some(payload.snapshot_spec_revision.as_str())
            || crate::app::root::planner_pass::spec_revision(project, &payload.feature_uid)
                .ok()
                .as_deref()
                != Some(payload.snapshot_spec_revision.as_str())
        {
            return None;
        }
        let observation = settings.discovered.get(&route.provider_id)?;
        if observation.checked_at_unix_ms <= route.observed_at_unix_ms {
            return None;
        }
        Some(crate::core::planning_work::ReadinessEvaluationRequest {
            interview_feature: None,
            work_key: card.key.clone(),
            feature_uid: payload.feature_uid.clone(),
            spec_revision: payload.snapshot_spec_revision.clone(),
        })
    })
}
