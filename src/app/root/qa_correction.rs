use super::{KooladeApp, Screen};
mod dispatch;
mod evidence;
pub(in crate::app::root) use dispatch::validate_dispatch_state;
use evidence::validated_context;

pub(in crate::app::root) fn resume_available(
    project: &crate::app::session::Project,
    ticket: &str,
) -> bool {
    let Some(document) = project
        .task_documents
        .iter()
        .find(|document| document.path == ticket)
    else {
        return false;
    };
    let Some(metadata) = document.metadata.as_ref() else {
        return false;
    };
    let Ok(Some(task)) = crate::core::lifecycle::LifecycleStore::new(&project.state.planning_store)
        .task_for_planning_item(&metadata.uid)
    else {
        return false;
    };
    let Some(authorization) = task.qa_correction_authorization.as_ref() else {
        return false;
    };
    let Some(implementation) = project.implementation_states.get(ticket) else {
        return false;
    };
    let active = project.active_implementations.contains_key(ticket)
        || project.task_turns.contains_key(ticket)
        || project.queue.current_ticket.as_deref() == Some(ticket)
        || project.queue.waiting_for_capacity.contains(ticket);
    dispatch::resume_task_state_is_safe(
        task.phase,
        task.qa_correction_authorization.is_some(),
        active,
    ) && task.task_uid == authorization.task_uid
        && task.has_current_qa_correction_review()
        && implementation.status
            == crate::core::implementation::ImplementationStatus::AwaitingApproval
        && implementation.pr_url.is_none()
        && implementation.pr_state.is_none()
        && implementation.pr_details.is_none()
        && implementation.manager_repair_context.is_none()
        && implementation.verified_head.as_deref() == Some(authorization.reviewed_head_sha.as_str())
}

impl KooladeApp {
    pub(super) fn authorize_qa_correction(
        &mut self,
        ticket: &str,
        revision: u64,
        run_id: &str,
        proposal_sha256: &str,
        guidance: &str,
    ) {
        if guidance.trim().is_empty()
            || guidance.len() > crate::core::planning_work::MAX_TASK_DECISION_BYTES
        {
            self.toasts.warning(
                "Enter a nonempty correction direction within the task decision size limit.",
            );
            return;
        }
        let source_context_result = match &self.screen {
            Screen::Connected(project) => {
                validated_context(project, ticket, revision, run_id, proposal_sha256)
                    .map(|(_, _, source)| source)
                    .map_err(|error| format!("Cannot prepare correction direction: {error:#}"))
            }
            Screen::Welcome => Err("Connect a project before authorizing a QA correction.".into()),
        };
        let source_context = match source_context_result {
            Ok(context) => context,
            Err(error) => {
                self.toasts.warning(error);
                return;
            }
        };
        if !self.submit_qa_correction_decision(ticket, guidance, source_context) {
            self.toasts
                .warning("The correction direction could not be saved as an active task decision.");
            return;
        }
        let result = match &mut self.screen {
            Screen::Connected(project) => {
                apply(project, ticket, revision, run_id, proposal_sha256, guidance)
            }
            Screen::Welcome => Err("Connect a project before authorizing a QA correction.".into()),
        };
        match result {
            Ok(()) => {
                self.toasts.success("QA correction authorized from the reviewed Incomplete report. Resuming the same task implementation.");
                self.start_qa_correction_implementation(ticket.to_owned());
            }
            Err(error) => self.toasts.warning(error),
        }
    }

    pub(super) fn resume_authorized_qa_correction(&mut self, ticket: &str) {
        let validation = match &self.screen {
            Screen::Connected(project) if resume_available(project, ticket) => {
                validate_dispatch_state(project, ticket)
            }
            Screen::Connected(_) => Err(
                "The authorized QA correction is stale or already active; refresh Task Details."
                    .into(),
            ),
            Screen::Welcome => Err("Connect a project before resuming this QA correction.".into()),
        };
        if let Err(error) = validation {
            self.toasts.warning(error);
            return;
        }
        self.start_qa_correction_implementation(ticket.to_owned());
    }
}

fn apply(
    project: &mut crate::app::session::Project,
    ticket: &str,
    revision: u64,
    run_id: &str,
    proposal_sha256: &str,
    guidance: &str,
) -> Result<(), String> {
    let (task, _, evidence_context) =
        validated_context(project, ticket, revision, run_id, proposal_sha256)
            .map_err(|error| format!("Cannot apply QA correction approval: {error:#}"))?;
    let message_id = project
        .task_chats
        .messages
        .get(ticket)
        .and_then(|messages| {
            messages.iter().rev().find(|message| {
                message.role == crate::domain::ChatRole::User && message.text == guidance
            })
        })
        .map(|message| message.id.clone())
        .ok_or_else(|| {
            "The saved correction message could not be bound to its decision.".to_owned()
        })?;
    use sha2::Digest as _;
    let expected_context_sha256 =
        format!("{:x}", sha2::Sha256::digest(evidence_context.as_bytes()));
    let document = project
        .task_documents
        .iter()
        .find(|document| document.path == ticket)
        .ok_or_else(|| "The correction task disappeared from the board.".to_owned())?;
    let directions = crate::app::root::implementation_decision::task_context(
        &project.state.planning_store,
        document,
    )
    .map_err(|error| format!("Cannot validate current task decision owner: {error:#}"))?
    .ok_or_else(|| "The current task decision owner is missing.".to_owned())?;
    let decision = crate::core::planning_work::load(&project.state.planning_store)
        .map_err(|e| e.to_string())?
        .into_iter()
        .flat_map(|owner| owner.task_decisions)
        .find(|decision| {
            decision.task_uid == task.task_uid
                && decision.source_message_id == message_id
                && decision.source_context_sha256 == expected_context_sha256
                && decision.text == guidance
                && decision.source
                    == crate::core::planning_work::TaskDecisionSourceV1::ExplicitImplementationDirection
                && decision.authorization_receipt.source_message_id == message_id
                && decision.status == crate::core::planning_work::TaskDecisionStatusV1::Active
                && decision.approved_plan_sha256 == task.approved_plan_sha256
                && decision.task_intent_uid == document.metadata.as_ref().and_then(|m| m.task_intent_uid.clone()).unwrap_or_default()
                && directions.latest_decision_uid == decision.decision_uid
                && &directions.latest_direction == decision
        })
        .ok_or_else(|| {
            "The correction message is not a genuine active decision for the current task plan."
                .to_owned()
        })?;
    let evidence: serde_json::Value =
        serde_json::from_str(&evidence_context).map_err(|e| e.to_string())?;
    let authorization = crate::core::lifecycle::QaCorrectionAuthorizationV1 {
        task_uid: task.task_uid.clone(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        qa_run_id: run_id.to_owned(),
        report_sha256: evidence["prior_result"]
            .as_str()
            .ok_or("Incomplete report digest is missing")?
            .to_owned(),
        evidence_manifest_sha256: evidence["prior_evidence"]
            .as_str()
            .ok_or("QA evidence digest is missing")?
            .to_owned(),
        review_receipt_uid: task
            .code_review
            .as_ref()
            .map(|r| r.receipt_uid.clone())
            .ok_or("Independent review receipt is missing")?,
        review_subject_sha256: task
            .reviewed_code_subject_sha256
            .clone()
            .ok_or("Reviewed subject is missing")?,
        reviewed_head_sha: task
            .reviewed_code_head_sha
            .clone()
            .ok_or("Reviewed head is missing")?,
        reviewed_diff_sha256: task
            .implementation_sha256
            .clone()
            .ok_or("Reviewed diff is missing")?,
        operator_decision_uid: decision.decision_uid,
        operator_message_id: message_id,
        operator_created_at_unix_ms: decision.created_at_unix_ms,
        operator_source_context_sha256: decision.source_context_sha256.clone(),
        direction_sha256: decision.authorization_receipt.subject_sha256.clone(),
        authorized_at_revision: task.revision,
    };
    crate::core::lifecycle::LifecycleStore::new(&project.state.planning_store)
        .apply_task_event(
            &task.task_uid,
            task.revision,
            &uuid::Uuid::new_v4().hyphenated().to_string(),
            crate::core::lifecycle::TaskEvent::AuthorizeQaCorrection { authorization },
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}
