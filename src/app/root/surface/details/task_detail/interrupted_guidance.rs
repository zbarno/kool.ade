use crate::app::session::Project;

pub(super) fn binding(
    project: &Project,
    ticket: &str,
    record: &crate::core::implementation::Implementation,
    lifecycle: Option<&crate::ui::task_detail::LifecycleView>,
    active: bool,
    conversation_active: bool,
    auto_build: bool,
) -> Option<crate::ui::task_detail::InterruptedGuidanceBinding> {
    use sha2::Digest as _;
    if active
        || conversation_active
        || auto_build
        || project.queue.auto_build
        || project.queue.waiting_for_capacity.contains(ticket)
        || project.queue.current_ticket.as_deref() == Some(ticket)
        || project.queue.blocked.contains_key(ticket)
        || record.status != crate::core::implementation::ImplementationStatus::Implementing
    {
        return None;
    }
    let lifecycle = lifecycle?;
    let repair_review = lifecycle.task_phase == crate::core::lifecycle::TaskPhase::Repairing
        && lifecycle.code_review.as_ref().is_some_and(|review| {
            review.decision == crate::core::lifecycle::GateDecision::ChangesRequested
                && review.subject_uid == lifecycle.task_uid
        })
        && lifecycle
            .code_review_attempts
            .iter()
            .rev()
            .find(|attempt| {
                attempt.subject_uid == lifecycle.task_uid
                    && attempt.actor == crate::core::lifecycle::GateActor::IndependentReviewer
                    && attempt.decision == crate::core::lifecycle::GateDecision::ChangesRequested
            })
            .is_some_and(|attempt| {
                lifecycle
                    .code_review
                    .as_ref()
                    .is_some_and(|review| review.receipt_uid == attempt.receipt_uid)
            });
    let ready = lifecycle.task_phase == crate::core::lifecycle::TaskPhase::Ready
        && lifecycle.code_review.is_none();
    if !(ready || repair_review)
        || lifecycle.runtime_qa.is_some()
        || lifecycle.spec_reconciliation.is_some()
        || lifecycle.pull_request_status.is_some()
        || record.pr_url.is_some()
        || record.pr_state.is_some()
    {
        return None;
    }
    let document = project
        .task_documents
        .iter()
        .find(|doc| doc.path == ticket)?;
    let planning_item_uid = document.metadata.as_ref()?.uid.clone();
    if document.identity.as_ref()?.uid != planning_item_uid
        || record.task_uid.as_deref() != Some(planning_item_uid.as_str())
    {
        return None;
    }
    let bytes = crate::core::implementation::serialize_state(record).ok()?;
    Some(crate::ui::task_detail::InterruptedGuidanceBinding {
        task_uid: lifecycle.task_uid.clone(),
        planning_item_uid,
        task_revision: lifecycle.task_revision,
        implementation_sha256: format!("{:x}", sha2::Sha256::digest(&bytes)),
    })
}
