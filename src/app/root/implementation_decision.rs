//! Save an explicit implementation decision without launching a planner turn.
use super::{KooladeApp, Screen};
mod consolidated_repair;
#[cfg(test)]
mod context;
mod corrective_plan;
#[cfg(test)]
mod failed_checklist_adoption;
mod interrupted_guidance;
mod submit;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use context::{latest_context, latest_context_for};
#[cfg(test)]
pub(crate) use failed_checklist_adoption::adopt_failed_checklist_for_test;
pub(super) use interrupted_guidance::{
    context as interrupted_context, validate as validate_interrupted_guidance,
};

pub(super) fn validated_blocking_scope(
    project: &crate::app::session::Project,
    task: &crate::core::lifecycle::TaskRecord,
) -> anyhow::Result<(
    crate::core::implementation::ManagerCodeReviewFindings,
    crate::core::lifecycle::GateReceipt,
    Vec<String>,
)> {
    consolidated_repair::current_blocking_scope(project, task)
}

#[cfg(test)]
pub(crate) fn current_blocking_scope_for_test(
    project: &crate::app::session::Project,
    task: &crate::core::lifecycle::TaskRecord,
) -> anyhow::Result<(
    crate::core::implementation::ManagerCodeReviewFindings,
    crate::core::lifecycle::GateReceipt,
    Vec<String>,
)> {
    validated_blocking_scope(project, task)
}

pub(super) fn task_context(
    planning: &crate::artifacts::planning_store::PlanningStore,
    document: &crate::artifacts::task_docs::TaskDocument,
) -> anyhow::Result<Option<crate::core::planning_work::ValidatedTaskDirections>> {
    let Some(metadata) = document.metadata.as_ref() else {
        return Ok(None);
    };
    let Some(task_intent_uid) = metadata.task_intent_uid.as_deref() else {
        return Ok(None);
    };
    let task = task_for_document(planning, &metadata.uid)?;
    let work = crate::core::planning_work::load(planning)?;
    let root = work
        .iter()
        .find(|item| item.uid == task_intent_uid)
        .ok_or_else(|| anyhow::anyhow!("TaskIntent decision owner is missing"))?;
    anyhow::ensure!(
        root.feature_uid
            .as_deref()
            .is_none_or(|uid| uid == task.feature_uid),
        "Task decision feature identity does not match its TaskIntent"
    );
    if root.task_decisions.iter().any(|decision| {
        decision.task_uid == task.task_uid
            && decision.status == crate::core::planning_work::TaskDecisionStatusV1::Active
    }) {
        anyhow::ensure!(
            root.task_intent_cycle_uid.as_deref() == metadata.task_intent_cycle_uid.as_deref(),
            "Task decisions are stale for the current TaskIntent cycle"
        );
    }
    crate::core::planning_work::task_decision_bundle(
        &root.task_decisions,
        &task.task_uid,
        task_intent_uid,
        metadata.task_intent_cycle_uid.as_deref(),
        &task.feature_uid,
        task.task_spec_sha256.as_deref().unwrap_or_default(),
        &task.approved_plan_sha256,
    )
}

fn task_for_document(
    planning: &crate::artifacts::planning_store::PlanningStore,
    planning_item_uid: &str,
) -> anyhow::Result<crate::core::lifecycle::TaskRecord> {
    crate::core::lifecycle::LifecycleStore::new(planning)
        .task_for_planning_item(planning_item_uid)?
        .ok_or_else(|| anyhow::anyhow!("saved task record missing"))
}

impl KooladeApp {
    pub(super) fn submit_implementation_decision(&mut self, key: &str) -> bool {
        self.submit_implementation_decision_inner(key, false, None, None, false)
    }

    pub(super) fn submit_qa_correction_decision(
        &mut self,
        key: &str,
        draft: &str,
        source_context: String,
    ) -> bool {
        let previous = match &mut self.screen {
            Screen::Connected(project) => project
                .task_chats
                .drafts
                .insert(key.to_owned(), draft.to_owned()),
            Screen::Welcome => return false,
        };
        let submitted =
            self.submit_implementation_decision_inner(key, false, Some(source_context), None, true);
        if let Some(previous) = previous.filter(|previous| previous != draft)
            && let Screen::Connected(project) = &mut self.screen
        {
            project.task_chats.drafts.insert(key.to_owned(), previous);
        }
        submitted
    }

    pub(super) fn submit_consolidated_repair_approval(
        &mut self,
        key: &str,
        draft: &str,
        binding: &crate::ui::task_detail::ConsolidatedRepairApprovalBinding,
    ) -> bool {
        if let Screen::Connected(project) = &mut self.screen {
            project
                .task_chats
                .drafts
                .insert(key.to_owned(), draft.to_owned());
        }
        self.submit_implementation_decision_inner(key, false, None, Some(binding.clone()), false)
    }

    pub(super) fn submit_interrupted_implementation_guidance(
        &mut self,
        key: &str,
        draft: &str,
        binding: &crate::ui::task_detail::InterruptedGuidanceBinding,
    ) -> bool {
        let result = match &self.screen {
            Screen::Connected(project) => validate_interrupted_guidance(project, key, binding)
                .map_err(|error| error.to_string()),
            Screen::Welcome => Err("Connect a project before submitting guidance.".into()),
        };
        if let Err(error) = result {
            self.toasts.warning(error);
            return false;
        }
        let source_context = match &self.screen {
            Screen::Connected(project) => project.implementation_states.get(key).map(|record| {
                interrupted_context(
                    &project.state.repo_root,
                    key,
                    &record.detail,
                    &binding.implementation_sha256,
                )
            }),
            Screen::Welcome => None,
        };
        let Some(source_context) = source_context else {
            return false;
        };
        if let Screen::Connected(project) = &mut self.screen {
            project
                .task_chats
                .drafts
                .insert(key.to_owned(), draft.to_owned());
        }
        self.submit_implementation_decision_inner(key, true, Some(source_context), None, false)
    }
}
