use super::session::Project;
use crate::{
    artifacts::reference_selection::PlannerReferenceBinding, core::planning_work::WorkKind,
    ui::task_detail::PlannerReferenceCard,
};

fn binding_for_work(project: &Project, work_key: &str) -> Result<PlannerReferenceBinding, String> {
    let mut cards = project
        .planning_work
        .iter()
        .filter(|work| work.key == work_key && work.kind == WorkKind::PlanConfirmation);
    let card = cards
        .next()
        .ok_or("The canonical plan review card is unavailable")?;
    if cards.next().is_some() {
        return Err("Multiple canonical plan review cards share this work key".into());
    }
    let payload = card
        .plan_confirmation
        .as_ref()
        .ok_or("The plan review has no assessed snapshot")?;
    let feature_id = card
        .feature_id
        .as_deref()
        .ok_or("The plan review has no feature identity")?;
    let (feature_id, markdown) = super::plan_confirmation_sync::confirmation_feature(
        &project.state,
        card,
        feature_id,
        &payload.snapshot_spec_revision,
    )?;
    let readiness = crate::core::planning::QuestionStore::new(&project.state.planning_store)
        .load_readiness(&payload.feature_uid)
        .map_err(|error| error.to_string())?
        .ok_or("The plan review has no current readiness revision")?
        .0;
    if readiness.spec_revision.as_deref() != Some(payload.snapshot_spec_revision.as_str()) {
        return Err("The plan review readiness is stale for this specification".into());
    }
    let source = crate::core::source_workspace::PlanningSource::for_feature(
        &project.state.planning_store,
        &project.planning_work,
        &payload.feature_uid,
        readiness.plan_revision,
        &project.state.repo_root,
    )?
    .ok_or("The root planning source is unsupported on this platform")?;
    let workspace = source.workspace_ref(project.state.planning_store.project_id);
    let spec_revision = super::planner_pass::spec_revision_for_markdown(
        &project.state.planning_store,
        &payload.feature_uid,
        &feature_id,
        &markdown,
    )?;
    if spec_revision != payload.snapshot_spec_revision {
        return Err("The plan review specification changed".into());
    }
    Ok(PlannerReferenceBinding {
        project_id: project.state.planning_store.project_id,
        workspace_id: format!(
            "{}:{}:{}",
            workspace.project_id, workspace.task_id, workspace.source_sha
        ),
        task_id: workspace.task_id,
        feature_uid: payload.feature_uid.clone(),
        feature_id,
        spec_revision,
        plan_revision: Some(payload.snapshot_content_hash.clone()),
    })
}

pub(crate) fn binding_for_planner(
    project: &Project,
    feature_uid: &str,
) -> Result<(PlannerReferenceBinding, String), String> {
    let cards = project
        .planning_work
        .iter()
        .filter(|work| {
            work.kind == WorkKind::PlanConfirmation
                && work.feature_uid.as_deref() == Some(feature_uid)
        })
        .collect::<Vec<_>>();
    if cards.len() != 1 {
        return Err("The feature has no unique canonical plan review card".into());
    }
    let card = cards[0];
    let payload = card
        .plan_confirmation
        .as_ref()
        .ok_or("The plan review has no assessed snapshot")?;
    if card.feature_id.is_none() {
        return Err("The plan review has no feature identity".into());
    }
    super::plan_confirmation_sync::confirmation_feature(
        &project.state,
        card,
        card.feature_id.as_deref().unwrap_or_default(),
        &payload.snapshot_spec_revision,
    )?;
    let readiness = crate::core::planning::QuestionStore::new(&project.state.planning_store)
        .load_readiness(feature_uid)
        .map_err(|error| error.to_string())?
        .ok_or("The plan review has no current readiness revision")?
        .0;
    if readiness.spec_revision.as_deref() != Some(payload.snapshot_spec_revision.as_str()) {
        return Err("The plan review is stale for the current specification".into());
    }
    let binding = binding_for_work(project, &card.key)?;
    if binding.plan_revision.as_deref() != Some(payload.snapshot_content_hash.as_str()) {
        return Err("The plan review snapshot changed".into());
    }
    Ok((binding, payload.snapshot_content_hash.clone()))
}

pub(crate) fn select(
    project: &mut Project,
    work_key: &str,
    relative_path: &str,
    expected_revision: &str,
) -> Result<(), String> {
    let binding = binding_for_work(project, work_key)?;
    let (_, revision) = crate::artifacts::reference_selection::select_with_revision(
        &project.state.planning_store,
        relative_path,
        binding,
        expected_revision,
    )?;
    project.state.baseline_planning_revision = revision;
    Ok(())
}

pub(crate) fn clear(
    project: &mut Project,
    work_key: &str,
    expected_revision: &str,
) -> Result<(), String> {
    let binding = binding_for_work(project, work_key)?;
    let revision = crate::artifacts::reference_selection::clear_with_revision(
        &project.state.planning_store,
        &binding,
        expected_revision,
    )?;
    project.state.baseline_planning_revision = revision;
    Ok(())
}

pub(crate) fn card(project: &Project, work_key: &str) -> PlannerReferenceCard {
    let supported = crate::artifacts::reference_selection::supported_platform();
    let expected_revision = project.state.baseline_planning_revision.clone();
    let mut error = None;
    if !supported {
        error = Some("Private Planner references are supported only on Linux hosts with a supported local runtime".into());
    }
    let binding = match binding_for_work(project, work_key) {
        Ok(binding) => Some(binding),
        Err(problem) => {
            error = Some(problem);
            None
        }
    };
    let imports = if supported {
        crate::artifacts::imports_io::list_imports_in_store(&project.state.planning_store)
            .unwrap_or_else(|problem| {
                error.get_or_insert_with(|| problem.to_string());
                Vec::new()
            })
            .into_iter()
            .filter(|entry| crate::artifacts::imports_io::is_textual_import_name(&entry.name))
            .map(|entry| (format!("planning/imports/{}", entry.name), entry.bytes))
            .collect()
    } else {
        Vec::new()
    };
    let selected = match supported
        .then_some(binding.as_ref())
        .flatten()
        .map(|binding| {
            crate::artifacts::reference_selection::load_current(
                &project.state.planning_store,
                binding,
            )
        }) {
        Some(Ok(snapshot)) => Some(snapshot),
        Some(Err(problem)) if problem == "No selected Planner reference" => None,
        Some(Err(problem)) => {
            error = Some(problem);
            None
        }
        None => None,
    };
    PlannerReferenceCard {
        supported,
        imports,
        selected,
        expected_revision,
        work_key: work_key.to_owned(),
        error,
    }
}

pub(crate) fn selected_for_pass(
    project: &Project,
    feature_uid: &str,
    workspace: &crate::execution::contract::WorkspaceRef,
    current_spec_revision: Option<&str>,
) -> Result<Option<crate::artifacts::reference_selection::PlannerReferenceLease>, String> {
    let feature_id = project
        .state
        .active_features
        .iter()
        .find_map(|(id, markdown)| {
            crate::domain::ArtifactIdentity::from_markdown(markdown)
                .ok()
                .flatten()
                .filter(|identity| identity.uid == feature_uid)
                .map(|_| id.clone())
        })
        .ok_or_else(|| "the clarified feature is no longer active".to_owned())?;
    let has_selection = crate::artifacts::reference_selection::has_selection(
        &project.state.planning_store,
        project.state.planning_store.project_id,
        &workspace.task_id,
        &feature_id,
    )?;
    if !crate::artifacts::reference_selection::supported_platform() {
        ensure_unsupported_route_has_no_selection(has_selection)?;
        return Ok(None);
    }
    if !has_selection {
        return Ok(None);
    }
    let current_spec_revision = current_spec_revision.ok_or_else(|| {
        "Selected Planner reference cannot be validated against the current specification"
            .to_owned()
    })?;
    let (binding, _) = binding_for_planner(project, feature_uid)?;
    let actual_workspace_id = format!(
        "{}:{}:{}",
        workspace.project_id, workspace.task_id, workspace.source_sha
    );
    if workspace.project_id != project.state.planning_store.project_id.to_string()
        || binding.project_id != project.state.planning_store.project_id
        || binding.task_id != workspace.task_id
        || binding.workspace_id != actual_workspace_id
        || binding.feature_id != feature_id
        || binding.spec_revision != current_spec_revision
    {
        return Err("Selected Planner reference does not match the current source workspace, feature, or specification".into());
    }
    let Some(lease) = crate::artifacts::reference_selection::prepare_lease(
        &project.state.planning_store,
        &binding,
    )?
    else {
        return Ok(None);
    };
    Ok(Some(lease))
}

fn ensure_unsupported_route_has_no_selection(has_selection: bool) -> Result<(), String> {
    if has_selection {
        Err("Selected Planner reference cannot be used on this unsupported source route".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::ensure_unsupported_route_has_no_selection;

    #[test]
    fn unsupported_source_route_rejects_a_selected_reference() {
        assert_eq!(
            ensure_unsupported_route_has_no_selection(true),
            Err(
                "Selected Planner reference cannot be used on this unsupported source route".into()
            )
        );
    }

    #[test]
    fn unsupported_source_route_allows_no_selection() {
        assert_eq!(ensure_unsupported_route_has_no_selection(false), Ok(()));
    }
}
