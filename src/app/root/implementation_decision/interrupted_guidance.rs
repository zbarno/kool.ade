use super::task_context;

pub(in crate::app::root) fn context(
    repo: &std::path::Path,
    ticket: &str,
    detail: &str,
    snapshot: &str,
) -> String {
    format!(
        "{}:interrupted-implementation:{snapshot}",
        crate::core::attention::answer_context(repo, ticket, detail)
    )
}

pub(in crate::app::root) fn validate(
    project: &crate::app::session::Project,
    key: &str,
    binding: &crate::ui::task_detail::InterruptedGuidanceBinding,
) -> anyhow::Result<()> {
    use sha2::Digest as _;
    let workflow = crate::artifacts::task_docs::load_workflow(&project.state.planning_store)?;
    let documents =
        crate::artifacts::task_docs::load_board(&project.state.planning_store, &workflow);
    let mut queue =
        crate::core::implementation_queue::Queue::load(&project.state.planning_store.root)?;
    queue
        .bind_task_documents(&documents)
        .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(!queue.auto_build, "Auto-build is enabled.");
    anyhow::ensure!(
        !project.active_implementations.contains_key(key)
            && !project.task_turns.contains_key(key)
            && !queue.waiting_for_capacity.contains(key)
            && queue.current_ticket.as_deref() != Some(key)
            && !queue.blocked.contains_key(key),
        "The task is active or queued and can no longer accept interrupted guidance."
    );
    let document = documents
        .iter()
        .find(|document| document.path == key)
        .ok_or_else(|| {
            anyhow::anyhow!("The task document changed before guidance was submitted.")
        })?;
    anyhow::ensure!(
        document
            .identity
            .as_ref()
            .is_some_and(|identity| identity.uid == binding.planning_item_uid)
            && document
                .metadata
                .as_ref()
                .is_some_and(|metadata| metadata.uid == binding.planning_item_uid),
        "The task identity changed before guidance was submitted."
    );
    let task = crate::core::lifecycle::LifecycleStore::new(&project.state.planning_store)
        .task_for_planning_item(&binding.planning_item_uid)?
        .ok_or_else(|| anyhow::anyhow!("saved task record missing"))?;
    let repair_review = task.phase == crate::core::lifecycle::TaskPhase::Repairing
        && task.code_review.as_ref().is_some_and(|current| {
            let latest_requested_change = task.review_history.iter().rev().find(|review| {
                review.subject_uid == task.task_uid
                    && review.actor == crate::core::lifecycle::GateActor::IndependentReviewer
                    && review.decision == crate::core::lifecycle::GateDecision::ChangesRequested
            });
            current.subject_uid == task.task_uid
                && current.decision == crate::core::lifecycle::GateDecision::ChangesRequested
                && latest_requested_change
                    .is_some_and(|review| review.receipt_uid == current.receipt_uid)
        });
    let ready =
        task.phase == crate::core::lifecycle::TaskPhase::Ready && task.code_review.is_none();
    anyhow::ensure!(
        task.task_uid == binding.task_uid
            && task.planning_item_uid.as_deref() == Some(binding.planning_item_uid.as_str())
            && task.revision == binding.task_revision
            && (ready || repair_review)
            && task.runtime_qa.is_none()
            && task.spec_reconciliation.is_none()
            && task.pr_work_item_uid.is_none(),
        "The stored task revision, repair authorization, or lifecycle phase changed before guidance was submitted."
    );
    let _prior_directions = task_context(&project.state.planning_store, document)?;
    let record = crate::core::implementation::load_with_store(
        &project.state.planning_store,
        &project.state.planning_store.root,
        key,
    )
    .ok_or_else(|| anyhow::anyhow!("The saved implementation snapshot is no longer available."))?;
    let snapshot = crate::core::implementation::serialize_state(&record)?;
    anyhow::ensure!(
        record.status == crate::core::implementation::ImplementationStatus::Implementing
            && record.ticket == key
            && record.task_uid.as_deref() == Some(binding.planning_item_uid.as_str())
            && format!("{:x}", sha2::Sha256::digest(&snapshot)) == binding.implementation_sha256,
        "The saved implementation snapshot changed before guidance was submitted."
    );
    anyhow::ensure!(
        record.pr_url.is_none() && record.pr_state.is_none(),
        "Review or approval state prevents interrupted guidance."
    );
    let cancelled = crate::persistence::cancelled_work::load(&project.state.planning_store)?;
    anyhow::ensure!(
        !cancelled.contains(&crate::persistence::cancelled_work::task_id(document))
            && !cancelled.contains(&crate::persistence::cancelled_work::planning_id(
                &binding.planning_item_uid,
            ))
            && !document
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.task_intent_uid.as_ref())
                .is_some_and(|uid| {
                    cancelled.contains(&crate::persistence::cancelled_work::planning_id(uid))
                }),
        "The task has been cancelled."
    );
    anyhow::ensure!(
        !crate::core::task_claim::is_claimed_by_another_process(
            &crate::persistence::state_root(),
            project.state.planning_store.project_id,
            &binding.planning_item_uid,
        )?,
        "Another Kool.ad/e process currently holds the task claim."
    );
    Ok(())
}
