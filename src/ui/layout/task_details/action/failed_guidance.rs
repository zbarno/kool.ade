use super::state;

pub(super) fn eligible(
    state: state::Presentation<'_>,
    brief: Option<&crate::core::attention::Brief>,
) -> bool {
    !state.view.cancelled
        && !state.active
        && !state.view.conversation_active
        && !state.decision_sent
        && state.column != 4
        && state.open_ask.is_none()
        && brief.is_none()
        && state.failure.is_some()
        && state.view.answer_context.is_some()
        && !state.view.auto_build
        && matches!(
            state.view.failure_disposition,
            Some(
                crate::core::implementation::RecoveryDisposition::AwaitCapabilityRefresh
                    | crate::core::implementation::RecoveryDisposition::UserAction
            )
        )
        && state.record.is_some_and(|record| {
            record.status == crate::core::implementation::ImplementationStatus::Blocked
        })
        && !crate::ui::layout::task_details::review::approval_required(state.record)
        && !crate::ui::layout::task_details::review::changes_requested(state.record)
        && state.view.lifecycle_pr_status.is_none()
}
