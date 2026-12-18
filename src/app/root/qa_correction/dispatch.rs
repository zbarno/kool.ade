pub(in crate::app::root) fn validate_dispatch_state(
    project: &crate::app::session::Project,
    ticket: &str,
) -> Result<(), String> {
    let document = project
        .task_documents
        .iter()
        .find(|document| document.path == ticket)
        .ok_or_else(|| "QA correction task disappeared before dispatch.".to_owned())?;
    let metadata = document
        .metadata
        .as_ref()
        .ok_or_else(|| "QA correction task identity disappeared before dispatch.".to_owned())?;
    let task = crate::core::lifecycle::LifecycleStore::new(&project.state.planning_store)
        .task_for_planning_item(&metadata.uid)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "QA correction lifecycle task disappeared before dispatch.".to_owned())?;
    let state = project
        .implementation_states
        .get(ticket)
        .ok_or_else(|| "Assigned implementation state disappeared before dispatch.".to_owned())?;
    let repository_id = crate::core::implementation::task_repository_id_with_store(
        &project.state.planning_store,
        ticket,
    )
    .map_err(|error| error.to_string())?;
    let authorization = task
        .qa_correction_authorization
        .as_ref()
        .ok_or_else(|| "QA correction authorization is missing before dispatch.".to_owned())?;
    let task_repository = state
        .task_repository
        .canonicalize()
        .map_err(|error| format!("Assigned task repository is unavailable: {error}"))?;
    let safe = dispatch_state_is_safe(
        state.status,
        state.pr_url.is_some() || state.pr_state.is_some() || state.pr_details.is_some(),
        state.verified_head.as_deref() == Some(authorization.reviewed_head_sha.as_str()),
        state.manager_repair_context.is_some(),
        state.repository_id.as_deref() == Some(repository_id.as_str())
            && state.task_uid.as_deref() == Some(metadata.uid.as_str()),
        state.task_repository_ready && task_repository.is_dir(),
    );
    let active = project.active_implementations.contains_key(ticket)
        || project.task_turns.contains_key(ticket)
        || project.queue.current_ticket.as_deref() == Some(ticket)
        || project.queue.waiting_for_capacity.contains(ticket);
    if !safe
        || !resume_task_state_is_safe(
            task.phase,
            task.qa_correction_authorization.is_some(),
            active,
        )
        || task.task_uid != authorization.task_uid
        || task.qa_correction_authorization.as_ref() != Some(authorization)
        || task.approved_plan_sha256 != authorization.approved_plan_sha256
        || task.reviewed_code_head_sha.as_deref() != Some(authorization.reviewed_head_sha.as_str())
        || task.implementation_sha256.as_deref()
            != Some(authorization.reviewed_diff_sha256.as_str())
        || task.reviewed_code_subject_sha256.as_deref()
            != Some(authorization.review_subject_sha256.as_str())
        || !task.has_current_qa_correction_review()
    {
        return Err(
            "QA correction dispatch no longer matches the assigned exact reviewed task checkout."
                .into(),
        );
    }
    let directions = crate::app::root::implementation_decision::task_context(
        &project.state.planning_store,
        document,
    )
    .map_err(|error| format!("Cannot revalidate the authorized task direction: {error:#}"))?
    .ok_or_else(|| "The authorized task direction is no longer active.".to_owned())?;
    let direction = &directions.latest_direction;
    if directions.latest_decision_uid != authorization.operator_decision_uid
        || direction.decision_uid != authorization.operator_decision_uid
        || direction.task_uid != task.task_uid
        || direction.task_intent_uid != metadata.task_intent_uid.as_deref().unwrap_or_default()
        || direction.source_message_id != authorization.operator_message_id
        || direction.authorization_receipt.source_message_id != authorization.operator_message_id
        || direction.source_context_sha256 != authorization.operator_source_context_sha256
        || direction.authorization_receipt.subject_sha256 != authorization.direction_sha256
        || direction.approved_plan_sha256 != task.approved_plan_sha256
        || direction.created_at_unix_ms != authorization.operator_created_at_unix_ms
        || direction.status != crate::core::planning_work::TaskDecisionStatusV1::Active
    {
        return Err(
            "The saved QA correction authorization or latest task direction is stale.".into(),
        );
    }
    Ok(())
}

pub(super) fn resume_task_state_is_safe(
    phase: crate::core::lifecycle::TaskPhase,
    has_authorization: bool,
    active: bool,
) -> bool {
    phase == crate::core::lifecycle::TaskPhase::Running && has_authorization && !active
}

fn dispatch_state_is_safe(
    status: crate::core::implementation::ImplementationStatus,
    has_pull_request: bool,
    exact_verified_head: bool,
    has_manager_repair_context: bool,
    assigned_repository_matches: bool,
    task_repository_is_ready: bool,
) -> bool {
    status == crate::core::implementation::ImplementationStatus::AwaitingApproval
        && !has_pull_request
        && exact_verified_head
        && !has_manager_repair_context
        && assigned_repository_matches
        && task_repository_is_ready
}

#[cfg(test)]
mod tests {
    use super::{dispatch_state_is_safe, resume_task_state_is_safe};

    #[test]
    fn correction_resume_requires_running_authorized_inactive_task() {
        assert!(resume_task_state_is_safe(
            crate::core::lifecycle::TaskPhase::Running,
            true,
            false
        ));
        assert!(!resume_task_state_is_safe(
            crate::core::lifecycle::TaskPhase::Running,
            false,
            false
        ));
        assert!(!resume_task_state_is_safe(
            crate::core::lifecycle::TaskPhase::AwaitingRuntimeQa,
            true,
            false
        ));
        assert!(!resume_task_state_is_safe(
            crate::core::lifecycle::TaskPhase::Running,
            true,
            true
        ));
    }

    #[test]
    fn correction_dispatch_requires_exact_reviewed_task_checkout_and_no_publication_context() {
        let status = crate::core::implementation::ImplementationStatus::AwaitingApproval;
        assert!(dispatch_state_is_safe(
            status, false, true, false, true, true
        ));
        assert!(!dispatch_state_is_safe(
            status, true, true, false, true, true
        ));
        assert!(!dispatch_state_is_safe(
            status, false, false, false, true, true
        ));
        assert!(!dispatch_state_is_safe(
            status, false, true, true, true, true
        ));
        assert!(!dispatch_state_is_safe(
            status, false, true, false, false, true
        ));
        assert!(!dispatch_state_is_safe(
            status, false, true, false, true, false
        ));
        assert!(!dispatch_state_is_safe(
            crate::core::implementation::ImplementationStatus::ReadyToPublish,
            false,
            true,
            false,
            true,
            true
        ));
    }
}
