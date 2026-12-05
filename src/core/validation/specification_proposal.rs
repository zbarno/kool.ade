use super::*;

pub(crate) fn validate_specification_proposal(
    envelope: &TurnEnvelope,
    state: &PlannerState,
    user: &CurrentUser,
    purpose: crate::core::workflow::TurnPurpose,
    user_replied_item_ids: &[String],
    user_message: &str,
) -> Result<NormalizedTurn, Vec<String>> {
    if purpose != crate::core::workflow::TurnPurpose::Interview
        || envelope.interview.is_some()
        || envelope
            .task_stories
            .as_ref()
            .is_some_and(|tasks| !tasks.is_empty())
        || envelope
            .task_outline
            .as_ref()
            .is_some_and(|tasks| !tasks.is_empty())
        || envelope.plans.is_some()
        || envelope.recommendation.is_some()
    {
        return Err(vec!["A specification proposal cannot advance an interview, compare plans or generate tasks.".into()]);
    }
    // A document proposal shares envelope validation with an interview. Only
    // an actual interview prepares a workflow update and resets brief readiness.
    let mut normalized = normalize_turn(
        envelope,
        state,
        user,
        purpose,
        user_replied_item_ids,
        user_message,
    )?;
    readiness::align_change_status(state, &mut normalized);
    Ok(normalized)
}
