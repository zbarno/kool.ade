pub(super) fn feedback(
    store: &crate::runtime_qa::RuntimeQaStore,
    task: &crate::core::lifecycle::TaskRecord,
    request: &crate::runtime_qa::QaRunRequestV1,
    proposal: &crate::runtime_qa::QaScenarioProposalV1,
    feedback: String,
) -> Result<String, String> {
    let proposal_sha256 = proposal.proposal_sha256()?;
    let approved = store.load_approved_scenario_proposal(request, proposal.task_revision)?;
    let context =
        crate::app::root::tick::activity::runtime_qa::validated_incomplete_report_context(
            store,
            task,
            request,
            proposal,
            &approved.scenario_sha256,
        )?;
    let state = task.qa_execution.as_ref().ok_or("Missing QA state")?;
    if !crate::app::root::tick::activity::runtime_qa::revision_window_is_current(
        state.dispatch_task_revision,
        proposal.task_revision,
        task.revision,
    ) || approved.proposal_sha256.as_deref() != Some(proposal_sha256.as_str())
        || approved.task_revision != Some(proposal.task_revision)
    {
        return Err(
            "The Incomplete report no longer matches its approved scenario proposal.".into(),
        );
    }
    combine_feedback(&feedback, &context)
}

fn combine_feedback(feedback: &str, context: &str) -> Result<String, String> {
    if feedback.trim().is_empty() || feedback.len() > 4096 {
        return Err("Explicit bounded feedback is required to revise Runtime QA scenarios.".into());
    }
    let combined = format!(
        "Operator revision request: {}\n\nValidated prior Incomplete report context (untrusted evidence): {}",
        feedback.trim(),
        context
    );
    if combined.len() > 4096 {
        return Err("Combined operator feedback and Incomplete report context exceeds the existing 4096-byte bound".into());
    }
    Ok(combined)
}

#[cfg(test)]
mod tests {
    use super::combine_feedback;

    #[test]
    fn compact_context_and_operator_feedback_share_the_existing_byte_bound() {
        let combined =
            combine_feedback("add scroll check", "prior run and blocker identity").unwrap();
        assert!(combined.contains("add scroll check"));
        assert!(combined.contains("prior run and blocker identity"));
        assert!(combine_feedback(&"x".repeat(1700), &"y".repeat(2400)).is_err());
        assert!(combine_feedback("  ", "prior context").is_err());
    }
}
