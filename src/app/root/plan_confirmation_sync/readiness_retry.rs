use super::*;

/// Re-arm the current readiness or feature brief request without changing
/// approval or publication state. Reconciliation claims the next dispatch.
pub(in crate::app::root) fn retry_readiness(
    project: &mut Project,
    key: &str,
    hash: &str,
) -> Result<(), String> {
    if project.active_turn.is_some()
        || project.activity.clarification_planner.is_some()
        || busy_keys(project).contains(key)
    {
        return Err("This plan card is busy or cancelled.".into());
    }
    let feature_uid = project
        .planning_work
        .iter()
        .find(|card| card.key == key)
        .and_then(|card| card.plan_confirmation.as_ref())
        .map(|payload| payload.feature_uid.as_str())
        .ok_or_else(|| "The plan review has no assessed snapshot.".to_owned())?;
    if project
        .planning_work
        .iter()
        .filter(|work| {
            work.parent_uid.is_none()
                && work.kind.starts_task_intent()
                && work.feature_uid.as_deref() == Some(feature_uid)
        })
        .count()
        > 1
    {
        return Err("Readiness retry is paused because multiple TaskIntent roots claim this feature. Resolve ownership on the canonical plan card first.".into());
    }
    let card = project
        .planning_work
        .iter_mut()
        .find(|card| card.key == key)
        .ok_or_else(|| "Reopen the plan card to retry readiness.".to_owned())?;
    let feature = card
        .feature_id
        .as_deref()
        .ok_or_else(|| "The plan card has no feature.".to_owned())?;
    let payload = card
        .plan_confirmation
        .as_ref()
        .ok_or_else(|| "The plan review has no assessed snapshot.".to_owned())?;
    use crate::core::planning_work::PlanNotReadyCause;
    if payload.snapshot_content_hash != hash
        || payload.ready
        || payload.interview_refresh.is_some()
        || !matches!(
            payload.cause,
            Some(
                PlanNotReadyCause::AssessmentNeeded
                    | PlanNotReadyCause::RequirementsOutstanding
                    | PlanNotReadyCause::InterviewNeeded
            )
        )
        || (payload.cause == Some(PlanNotReadyCause::RequirementsOutstanding)
            && payload.evaluation_prompted_for.as_deref()
                != Some(payload.snapshot_spec_revision.as_str()))
    {
        return Err("The plan card changed. Reopen it to see its current status.".into());
    }
    confirmation_feature(
        &project.state,
        card,
        feature,
        &payload.snapshot_spec_revision,
    )?;
    let retry_key = (
        key.to_owned(),
        payload.feature_uid.clone(),
        payload.snapshot_spec_revision.clone(),
    );
    let failed_attempt = project
        .activity
        .failed_readiness_retries
        .contains(&retry_key);
    // A saved route marks a verification/recovery in progress. Only the
    // matching failed attempt can be explicitly replaced with a fresh route.
    if payload.readiness_refresh.is_some() && !failed_attempt {
        return Err(
            "Readiness verification is still in progress. Wait for it to finish before retrying."
                .into(),
        );
    }
    let payload = card
        .plan_confirmation
        .as_mut()
        .expect("current payload checked");
    let previous_route = payload.readiness_refresh.take();
    let previous_prompt = payload.evaluation_prompted_for.take();
    if (previous_route.is_some() || previous_prompt.is_some())
        && let Err(error) = project.save_planning_work()
    {
        if let Some(payload) = project
            .planning_work
            .iter_mut()
            .find(|card| card.key == key)
            .and_then(|card| card.plan_confirmation.as_mut())
        {
            payload.readiness_refresh = previous_route;
            payload.evaluation_prompted_for = previous_prompt;
        }
        return Err(error);
    }
    project.activity.failed_readiness_retries.remove(&retry_key);
    Ok(())
}
