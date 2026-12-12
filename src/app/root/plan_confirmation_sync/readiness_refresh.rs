use crate::app::session::Project;

pub(crate) fn prepare_readiness(
    project: &mut Project,
    work_key: &str,
    current: Option<crate::harness::CapabilityRefreshBindingV1>,
    blocked: Option<String>,
) -> Result<bool, String> {
    let expected = project
        .planning_work
        .iter()
        .find(|card| card.key == work_key)
        .and_then(|card| card.plan_confirmation.as_ref())
        .ok_or_else(|| "The assessed plan card is no longer available.".to_owned())?
        .readiness_refresh
        .clone();
    if let Some(expected) = expected {
        let same = current
            .as_ref()
            .is_some_and(|route| route.same_route(&expected));
        if !same {
            if let Some(payload) = project
                .planning_work
                .iter_mut()
                .find(|card| card.key == work_key)
                .and_then(|card| card.plan_confirmation.as_mut())
            {
                payload.readiness_refresh = None;
            }
            project.save_planning_work()?;
            return Err("The coding tool or model changed during verification. Reassess readiness on its card.".into());
        }
        if let (Some(message), Some(observation)) = (blocked.as_ref(), current.as_ref())
            && observation.observed_at_unix_ms > expected.observed_at_unix_ms
        {
            let previous = expected.clone();
            if let Some(payload) = project
                .planning_work
                .iter_mut()
                .find(|card| card.key == work_key)
                .and_then(|card| card.plan_confirmation.as_mut())
            {
                payload.readiness_refresh = Some(observation.clone());
            }
            if let Err(error) = project.save_planning_work() {
                if let Some(payload) = project
                    .planning_work
                    .iter_mut()
                    .find(|card| card.key == work_key)
                    .and_then(|card| card.plan_confirmation.as_mut())
                {
                    payload.readiness_refresh = Some(previous);
                }
                return Err(format!(
                    "{message} The failed probe observation could not be recorded: {error}"
                ));
            }
        }
        return blocked.map_or(Ok(true), Err);
    }
    if let Some(message) = blocked {
        let Some(route) = current.filter(|route| route.is_valid()) else {
            return Err(message);
        };
        let payload = project
            .planning_work
            .iter_mut()
            .find(|card| card.key == work_key)
            .and_then(|card| card.plan_confirmation.as_mut())
            .ok_or_else(|| "The assessed plan card is no longer available.".to_owned())?;
        payload.readiness_refresh = Some(route);
        project.save_planning_work()?;
        return Ok(false);
    }
    Ok(true)
}

/// Consume a deferred route only after the matching readiness Planner has a
/// terminal result. Keeping the route until here also makes process restart
/// recoverable: a missing in-memory Planner leaves the durable route eligible.
pub(crate) fn finish_readiness(
    project: &mut Project,
    work_key: &str,
    feature_uid: &str,
    spec_revision: &str,
) -> bool {
    if crate::app::root::planner_pass::spec_revision(project, feature_uid)
        .ok()
        .as_deref()
        != Some(spec_revision)
    {
        return false;
    }
    let payload = project
        .planning_work
        .iter_mut()
        .find(|card| card.key == work_key)
        .and_then(|card| card.plan_confirmation.as_mut());
    let Some(payload) = payload.filter(|payload| {
        payload.feature_uid == feature_uid && payload.snapshot_spec_revision == spec_revision
    }) else {
        return false;
    };
    let Some(route) = payload.readiness_refresh.take() else {
        return false;
    };
    if let Err(error) = project.save_planning_work() {
        if let Some(payload) = project
            .planning_work
            .iter_mut()
            .find(|card| card.key == work_key)
            .and_then(|card| card.plan_confirmation.as_mut())
        {
            payload.readiness_refresh = Some(route);
        }
        project.activity.pending.push(format!(
            "The readiness Planner finished, but its deferred route could not be cleared: {error}"
        ));
        return false;
    }
    true
}

/// Clear a deferred route only after its Planner result was persisted. Failed
/// terminal outcomes keep the durable route for restart/manual recovery while
/// suppressing automatic redelivery for this exact snapshot in this process.
pub(crate) fn settle_readiness_result(
    project: &mut Project,
    readiness_work: Option<(String, String, String)>,
    result_saved: bool,
) {
    let Some((work_key, feature_uid, spec_revision)) = readiness_work else {
        return;
    };
    let retry_key = (work_key.clone(), feature_uid.clone(), spec_revision.clone());
    if result_saved && finish_readiness(project, &work_key, &feature_uid, &spec_revision) {
        project.activity.failed_readiness_retries.remove(&retry_key);
    } else {
        project.activity.failed_readiness_retries.insert(retry_key);
    }
    project.activity.readiness_planner_work = None;
}
