//! Save an explicit implementation decision without launching a planner turn.
use super::{ChatMessage, ChatRole, KooladeApp, Screen};
use sha2::Digest as _;
mod consolidated_repair;
#[cfg(test)]
mod context;
mod interrupted_guidance;
#[cfg(test)]
pub(super) use context::{latest_context, latest_context_for};
pub(super) use interrupted_guidance::{
    context as interrupted_context, validate as validate_interrupted_guidance,
};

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

    fn submit_implementation_decision_inner(
        &mut self,
        key: &str,
        allow_interrupted: bool,
        source_context: Option<String>,
        consolidated_repair_binding: Option<
            crate::ui::task_detail::ConsolidatedRepairApprovalBinding,
        >,
        qa_correction: bool,
    ) -> bool {
        let ambiguous_identity = match &mut self.screen {
            Screen::Connected(project) => project.task_conversation_identity_is_ambiguous(key),
            Screen::Welcome => false,
        };
        if ambiguous_identity {
            self.toasts.warning(
                "This board conversation has conflicting artifact identities. Your draft is preserved until Kool.ad/e repairs the board link.",
            );
            return false;
        }
        let Screen::Connected(project) = &mut self.screen else {
            return false;
        };
        let blocked = project.queue.blocked.contains_key(key)
            || project.implementation_states.get(key).is_some_and(|state| {
                state.status == crate::core::implementation::ImplementationStatus::Blocked
            })
            || (consolidated_repair_binding.is_some()
                && project.implementation_states.get(key).is_some_and(|state| {
                    state.status
                        == crate::core::implementation::ImplementationStatus::ChangesRequested
                }));
        let qa_correction_blocked = qa_correction && qa_correction_preflight(project, key).is_ok();
        let interrupted = project.implementation_states.get(key).is_some_and(|state| {
            state.status == crate::core::implementation::ImplementationStatus::Implementing
        });
        let safe_interrupted_resume = allow_interrupted
            && interrupted
            && !project.queue.auto_build
            && !project.active_implementations.contains_key(key)
            && !project.queue.waiting_for_capacity.contains(key)
            && project.queue.current_ticket.as_deref() != Some(key)
            && !project.queue.blocked.contains_key(key);
        if project.task_turns.contains_key(key)
            || !(blocked || safe_interrupted_resume || qa_correction_blocked)
        {
            return false;
        }
        let text = project
            .task_chats
            .drafts
            .get(key)
            .cloned()
            .unwrap_or_default();
        if text.trim().is_empty() {
            return false;
        }
        project.task_chats.ensure_loaded(&project.chat_slug);
        let mut message = ChatMessage::new(ChatRole::User, &text, Some(key.into()));
        let detail = project
            .queue
            .blocked
            .get(key)
            .map(|failure| failure.message.as_str())
            .or_else(|| {
                project
                    .implementation_states
                    .get(key)
                    .map(|state| state.detail.as_str())
            });
        message.answer_context = source_context.or_else(|| {
            detail.map(|detail| {
                crate::core::attention::answer_context(&project.state.repo_root, key, detail)
            })
        });
        let Some(metadata) = project
            .task_documents
            .iter()
            .find(|document| document.path == key)
            .and_then(|document| document.metadata.as_ref())
        else {
            if let Err(error) = project
                .task_chats
                .append(&project.chat_slug, key, vec![message])
            {
                self.toasts.warning(error);
                return false;
            }
            self.toasts.warning(
                "Saved this direction to task chat, but it will not guide a worker until task identity is repaired.",
            );
            return false;
        };
        let (Some(task_intent_uid), Some(source_context)) = (
            metadata.task_intent_uid.as_deref(),
            message.answer_context.as_deref(),
        ) else {
            if let Err(error) = project
                .task_chats
                .append(&project.chat_slug, key, vec![message])
            {
                self.toasts.warning(error);
                return false;
            }
            self.toasts.warning(
                "Saved this direction to task chat, but it will not guide a worker without a current TaskIntent and blocker scope.",
            );
            return false;
        };
        if text.len() > crate::core::planning_work::MAX_TASK_DECISION_BYTES {
            self.toasts
                .warning("This implementation direction is too large to save safely.");
            return false;
        }
        let task = match task_for_document(&project.state.planning_store, &metadata.uid) {
            Ok(task) => task,
            Err(error) => {
                self.toasts
                    .warning(format!("Cannot validate this task direction: {error}"));
                return false;
            }
        };
        let Some(task_spec_sha256) = task.task_spec_sha256.as_deref() else {
            self.toasts
                .warning("Cannot save a task direction before the task contract is validated.");
            return false;
        };
        if let Some(binding) = consolidated_repair_binding.as_ref()
            && let Err(error) =
                consolidated_repair::preflight(project, &task, &metadata.uid, binding)
        {
            self.toasts.warning(format!("{error:#}"));
            return false;
        }
        let created_at_unix_ms = chrono::Utc::now().timestamp_millis().max(1) as u64;
        let decision = crate::core::planning_work::TaskDecisionRecordV1 {
            schema_version: 1,
            decision_uid: uuid::Uuid::new_v4().hyphenated().to_string(),
            task_uid: task.task_uid.clone(),
            task_intent_uid: task_intent_uid.to_owned(),
            task_intent_cycle_uid: metadata.task_intent_cycle_uid.clone(),
            feature_uid: task.feature_uid.clone(),
            task_spec_sha256: task_spec_sha256.to_owned(),
            approved_plan_sha256: task.approved_plan_sha256.clone(),
            source_message_id: message.id.clone(),
            source_context_sha256: format!("{:x}", sha2::Sha256::digest(source_context.as_bytes())),
            source:
                crate::core::planning_work::TaskDecisionSourceV1::ExplicitImplementationDirection,
            authority: crate::core::lifecycle::GateActor::User,
            authorization_receipt: crate::core::planning_work::TaskDecisionAuthorityReceiptV1 {
                schema_version: 1,
                receipt_uid: uuid::Uuid::new_v4().hyphenated().to_string(),
                task_uid: task.task_uid.clone(),
                task_intent_uid: task_intent_uid.to_owned(),
                feature_uid: task.feature_uid.clone(),
                task_spec_sha256: task_spec_sha256.to_owned(),
                approved_plan_sha256: task.approved_plan_sha256.clone(),
                source_context_sha256: format!(
                    "{:x}",
                    sha2::Sha256::digest(source_context.as_bytes())
                ),
                source_message_id: message.id.clone(),
                subject_sha256: format!("{:x}", sha2::Sha256::digest(text.as_bytes())),
                recorded_at_unix_ms: created_at_unix_ms,
            },
            affected_requirement_ids: task.approved_requirement_ids.clone(),
            created_at_unix_ms,
            created_revision: 0,
            status: crate::core::planning_work::TaskDecisionStatusV1::Active,
            text: text.clone(),
        };
        if let Err(error) = project
            .task_chats
            .append(&project.chat_slug, key, vec![message])
        {
            self.toasts.warning(error);
            return false;
        }
        if let Err(error) = crate::core::planning_work::save_task_decision(
            &project.state.planning_store,
            task_intent_uid,
            decision.clone(),
        ) {
            self.toasts.warning(format!(
                "Cannot persist this implementation direction: {error:#}"
            ));
            return false;
        }
        if let Some(binding) = consolidated_repair_binding.as_ref()
            && let Err(error) =
                consolidated_repair::authorize(project, &task, task_intent_uid, &decision, binding)
        {
            self.toasts.warning(format!("{error:#}"));
            return false;
        }
        project.task_chats.drafts.remove(key);
        project.activity.pending.push(format!(
            "User supplied an implementation decision for {key}: {}",
            crate::core::context_build::clip(&text, 1200)
        ));
        true
    }
}

fn qa_correction_preflight(
    project: &crate::app::session::Project,
    key: &str,
) -> anyhow::Result<()> {
    let document = project
        .task_documents
        .iter()
        .find(|document| document.path == key)
        .ok_or_else(|| anyhow::anyhow!("QA correction task is missing"))?;
    let metadata = document
        .metadata
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("QA correction task identity is missing"))?;
    let task = crate::core::lifecycle::LifecycleStore::new(&project.state.planning_store)
        .task_for_planning_item(&metadata.uid)?
        .ok_or_else(|| anyhow::anyhow!("QA correction lifecycle task is missing"))?;
    let implementation = project
        .implementation_states
        .get(key)
        .ok_or_else(|| anyhow::anyhow!("QA correction implementation state is missing"))?;
    let repository_id = crate::core::implementation::task_repository_id_with_store(
        &project.state.planning_store,
        key,
    )?;
    anyhow::ensure!(
        task.phase == crate::core::lifecycle::TaskPhase::AwaitingRuntimeQa
            && task.qa_correction_authorization.is_none()
            && task
                .qa_execution
                .as_ref()
                .is_some_and(|qa| qa.has_blocked_incomplete_report())
            && implementation.status
                == crate::core::implementation::ImplementationStatus::AwaitingApproval
            && implementation.pr_url.is_none()
            && implementation.pr_state.is_none()
            && implementation.pr_details.is_none()
            && implementation.manager_repair_context.is_none()
            && implementation.task_uid.as_deref() == Some(metadata.uid.as_str())
            && implementation.repository_id.as_deref() == Some(repository_id.as_str())
            && implementation.verified_head.as_deref() == task.reviewed_code_head_sha.as_deref(),
        "QA correction no longer matches the assigned reviewed implementation"
    );
    Ok(())
}

#[cfg(test)]
mod tests;
