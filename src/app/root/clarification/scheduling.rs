use crate::app::session::Project;

/// Pick the next clarification planning revision when an applied main-chat
/// turn changes the active feature snapshot.
pub(super) fn for_changed_active_feature(
    project: &Project,
) -> Result<Option<(String, u64)>, String> {
    let Some((feature_id, markdown)) = project.state.active_feature.as_ref() else {
        return Ok(None);
    };
    let identity = crate::domain::ArtifactIdentity::from_markdown(markdown)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "updated feature has no stable identity".to_owned())?;
    let current_spec_revision = super::super::planner_pass::spec_revision_for_markdown(
        &project.state.planning_store,
        &identity.uid,
        feature_id,
        markdown,
    )?;
    for_snapshot(project, &identity.uid, &current_spec_revision, false)
}

/// Explicit requests reassess a current snapshot after new evidence arrives.
/// Automatic scheduling only starts when the specification itself changes.
pub(crate) fn for_snapshot(
    project: &Project,
    uid: &str,
    revision: &str,
    explicit: bool,
) -> Result<Option<(String, u64)>, String> {
    if project
        .activity
        .clarification_planner_identity
        .as_ref()
        .is_some_and(|(active_uid, _, active_revision)| {
            active_uid == uid && active_revision == revision
        })
    {
        return Ok(None);
    }
    let questions = crate::core::planning::QuestionStore::new(&project.state.planning_store);
    let current_questions = questions.list().map_err(|error| error.to_string())?;
    let existing_readiness = questions
        .load_readiness(uid)
        .map_err(|error| error.to_string())?;
    if let Some((readiness, _)) = &existing_readiness
        && readiness.spec_revision.as_deref() == Some(revision)
    {
        return Ok(explicit.then(|| (uid.to_owned(), readiness.plan_revision)));
    }
    let latest_plan_revision = current_questions
        .iter()
        .filter(|question| question.feature_uid == uid)
        .map(|question| question.plan_revision)
        .chain(
            existing_readiness
                .iter()
                .map(|(readiness, _)| readiness.plan_revision),
        )
        .max();
    let next_revision = match latest_plan_revision {
        Some(revision) => revision
            .checked_add(1)
            .ok_or_else(|| "clarification planning revision is exhausted".to_owned())?,
        None => 0,
    };
    Ok(Some((uid.to_owned(), next_revision)))
}
