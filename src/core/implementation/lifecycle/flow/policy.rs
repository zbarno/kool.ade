use super::*;

pub(in crate::core::implementation::lifecycle) fn exhausted_author_dispatch_blocked(
    exhausted: bool,
    validated_consolidated_authorization: bool,
    review_only_resume: bool,
) -> bool {
    exhausted && !validated_consolidated_authorization && !review_only_resume
}

pub(in crate::core::implementation::lifecycle) fn author_correction_budget_blocked(
    exhausted: bool,
    qa_correction: bool,
    consolidated_repair: bool,
) -> bool {
    exhausted && !qa_correction && !consolidated_repair
}

pub(in crate::core::implementation::lifecycle) fn correction_publication_mode(
    qa_correction: bool,
    configured: PublicationMode,
) -> PublicationMode {
    if qa_correction {
        PublicationMode::HoldForReview
    } else {
        configured
    }
}

pub(in crate::core::implementation::lifecycle) fn author_correction_selected(
    direction_correction: bool,
    exhausted_repair_correction: bool,
    qa_correction: bool,
) -> bool {
    direction_correction || exhausted_repair_correction || qa_correction
}

pub(in crate::core::implementation::lifecycle) fn review_retry_allowed(
    author_correction: bool,
    qa_reviewer_recovery: bool,
) -> bool {
    !author_correction && !qa_reviewer_recovery
}

pub(in crate::core::implementation::lifecycle) fn ensure_direction_candidate_changed(
    prior_head: &str,
    candidate_head: Option<&str>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        candidate_head.is_some_and(|head| head != prior_head),
        "The explicit implementation direction produced no changed candidate; refusing to redispatch the unchanged review"
    );
    Ok(())
}
