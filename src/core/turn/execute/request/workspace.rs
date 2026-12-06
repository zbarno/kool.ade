use super::*;
use crate::{
    core::{planning_work::WorkKind, source_workspace::AssignedSource},
    execution::contract::WorkspaceRef,
};
use std::path::PathBuf;

type BoundWorkspace = (PathBuf, Option<WorkspaceRef>);

pub(super) fn bind(
    state: &PlannerState,
    task: Option<&str>,
    cancel: &Arc<AtomicBool>,
    started: Instant,
) -> Result<BoundWorkspace, Box<TurnOutcome>> {
    let Some(key) = task else {
        return Ok((state.repo_root.clone(), None));
    };
    if crate::core::task_conversation::is_opportunity_conversation_key(key) {
        return Ok((state.repo_root.clone(), None));
    }
    let work = crate::core::planning_work::find_card(state, key);
    if let Some(card) = work
        .as_ref()
        .filter(|card| card.kind == WorkKind::PlanConfirmation)
    {
        let source = |detail: String| {
            Box::new(TurnOutcome::HarnessFailed {
                error: AppError::Other(format!(
                    "Cannot open the assigned checkout for plan clarification: {detail}"
                )),
                elapsed: started.elapsed(),
            })
        };
        let confirmation = card
            .plan_confirmation
            .as_ref()
            .ok_or_else(|| source("the plan confirmation record is missing".into()))?;
        let store = &state.planning_store;
        let work =
            crate::core::planning_work::load(store).map_err(|error| source(error.to_string()))?;
        let binding =
            AssignedSource::for_feature(store, &work, &confirmation.feature_uid).map_err(source)?;
        if let Some(binding) = binding {
            let (checkout, workspace) = binding
                .checkout(store, &state.repo_root, Arc::clone(cancel))
                .map_err(source)?;
            return Ok((checkout, Some(workspace)));
        }
    }
    let needs_source = work.as_ref().is_some_and(|work| {
        matches!(
            work.kind,
            crate::core::planning_work::WorkKind::Bug
                | crate::core::planning_work::WorkKind::Question
                | crate::core::planning_work::WorkKind::DocumentationRefresh
        )
    });
    if !needs_source {
        return Ok((state.repo_root.clone(), None));
    }
    let task_id = state
        .items
        .iter()
        .find(|item| item.conversation_key() == key)
        .and_then(|item| item.uid.clone())
        .or_else(|| work.map(|work| work.uid))
        .unwrap_or_else(|| uuid::Uuid::new_v4().hyphenated().to_string());
    let workspace = crate::core::source_workspace::bind(state, &task_id);
    if state.repo_root.join(".git").exists()
        && workspace.is_none()
        && !crate::core::source_workspace::is_unborn(state)
    {
        return Err(Box::new(TurnOutcome::HarnessFailed {
            error: AppError::Other("Cannot bind repository investigation to a verified source HEAD and task identity. Repair the selected workspace before retrying the saved answer.".into()),
            elapsed: started.elapsed(),
        }));
    }
    Ok((state.repo_root.clone(), workspace))
}
