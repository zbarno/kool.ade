pub(super) fn validated_context(
    project: &crate::app::session::Project,
    ticket: &str,
    revision: u64,
    run_id: &str,
    proposal_sha256: &str,
) -> anyhow::Result<(
    crate::core::lifecycle::TaskRecord,
    crate::runtime_qa::RuntimeQaStore,
    String,
)> {
    let doc = project
        .task_documents
        .iter()
        .find(|doc| doc.path == ticket)
        .ok_or_else(|| anyhow::anyhow!("The original task is no longer on this board."))?;
    let metadata = doc
        .metadata
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("The original task identity is missing."))?;
    let lifecycle = crate::core::lifecycle::LifecycleStore::new(&project.state.planning_store);
    let task = lifecycle
        .task_for_planning_item(&metadata.uid)?
        .ok_or_else(|| anyhow::anyhow!("The original lifecycle task is missing."))?;
    anyhow::ensure!(
        task.revision == revision
            && task.phase == crate::core::lifecycle::TaskPhase::AwaitingRuntimeQa
            && task.qa_correction_authorization.is_none(),
        "The task changed after this correction control was rendered. Refresh Task Details."
    );
    let execution = task
        .qa_execution
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("The original QA execution is missing."))?;
    let request = execution
        .request
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("The original QA request is missing."))?;
    anyhow::ensure!(
        request.qa_run_id == run_id && request.parent_task_uid == task.task_uid,
        "The approval no longer names the task's current original QA run."
    );
    let root = crate::runtime_qa::RuntimeQaStore::local_root_for_workspace(
        project.state.planning_store.project_id,
    )
    .map_err(anyhow::Error::msg)?;
    let store = crate::runtime_qa::RuntimeQaStore::new(root);
    let proposal = store
        .load_scenario_proposal(request)
        .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        proposal.task_revision.checked_add(2) == Some(task.revision)
            && execution.dispatch_task_revision == Some(proposal.task_revision)
            && proposal.proposal_sha256().map_err(anyhow::Error::msg)? == proposal_sha256,
        "The scenario proposal is stale or changed. Refresh Task Details."
    );
    let approved = store
        .load_approved_scenario_proposal(request, proposal.task_revision)
        .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        approved.task_revision == Some(proposal.task_revision)
            && approved.proposal_sha256.as_deref() == Some(proposal_sha256)
            && approved.execution_target
                == crate::runtime_qa::QaExecutionTargetV1::IsolatedContainer,
        "The exact scenario proposal does not have a current approval."
    );
    let evidence_context =
        crate::app::root::tick::activity::runtime_qa::validated_incomplete_report_context(
            &store,
            &task,
            request,
            &proposal,
            &approved.scenario_sha256,
        )
        .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        task.review_history.len() >= 8,
        "The lifecycle correction is available only after the eighth review is exhausted."
    );
    let implementation = project
        .implementation_states
        .get(ticket)
        .ok_or_else(|| anyhow::anyhow!("The assigned implementation state is missing."))?;
    let repository_id = crate::core::implementation::task_repository_id_with_store(
        &project.state.planning_store,
        ticket,
    )?;
    anyhow::ensure!(
        implementation.status
            == crate::core::implementation::ImplementationStatus::AwaitingApproval
            && implementation.pr_url.is_none()
            && implementation.pr_state.is_none()
            && implementation.pr_details.is_none()
            && implementation.manager_repair_context.is_none()
            && implementation.task_repository_ready
            && implementation.task_uid.as_deref() == Some(metadata.uid.as_str())
            && implementation.repository_id.as_deref() == Some(repository_id.as_str())
            && implementation.verified_head.as_deref() == task.reviewed_code_head_sha.as_deref()
            && implementation.verified_head.as_deref() == Some(request.code_head_sha.as_str()),
        "The assigned implementation is no longer the exact reviewed commit awaiting approval."
    );
    anyhow::ensure!(
        task.code_review
            .as_ref()
            .is_some_and(|receipt| receipt.actor
                == crate::core::lifecycle::GateActor::IndependentReviewer
                && receipt.decision == crate::core::lifecycle::GateDecision::Approved
                && receipt.subject_uid == task.task_uid
                && task
                    .review_history
                    .last()
                    .is_some_and(|last| last.receipt_uid == receipt.receipt_uid)),
        "The current independent approval for the original task head is missing."
    );
    let evidence: serde_json::Value =
        serde_json::from_str(&evidence_context).map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        evidence["untested_criteria"]
            .as_array()
            .is_some_and(|criteria| criteria
                .iter()
                .any(|id| id.as_str().is_some_and(|id| !id.trim().is_empty()))),
        "The Incomplete report does not contain a criterion explicitly marked Untested."
    );
    Ok((task, store, evidence_context))
}
