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
        && (state.failure.is_some() || interrupted_implementing(state.record))
        && state.view.answer_context.is_some()
        && (guidance_available(state.view.auto_build, state.view.failure_disposition)
            || (interrupted_implementing(state.record) && !state.view.auto_build))
        && (state.record.is_some_and(|record| {
            record.status == crate::core::implementation::ImplementationStatus::Blocked
        }) || (interrupted_implementing(state.record)
            && state.view.interrupted_guidance.is_some()))
        && !crate::ui::layout::task_details::review::approval_required(state.record)
        && !crate::ui::layout::task_details::review::changes_requested(state.record)
        && state.view.lifecycle_pr_status.is_none()
}

fn interrupted_implementing(record: Option<&crate::core::implementation::Implementation>) -> bool {
    record.is_some_and(|record| {
        record.status == crate::core::implementation::ImplementationStatus::Implementing
    })
}

fn guidance_available(
    auto_build: bool,
    disposition: Option<crate::core::implementation::RecoveryDisposition>,
) -> bool {
    match disposition {
        Some(crate::core::implementation::RecoveryDisposition::UserAction) => true,
        Some(crate::core::implementation::RecoveryDisposition::AwaitCapabilityRefresh) => {
            !auto_build
        }
        Some(crate::core::implementation::RecoveryDisposition::ExplicitResume) => !auto_build,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::guidance_available;
    use crate::core::implementation::RecoveryDisposition;

    #[test]
    fn stable_user_action_allows_guidance_when_auto_build_is_enabled() {
        assert!(guidance_available(
            true,
            Some(RecoveryDisposition::UserAction)
        ));
    }

    #[test]
    fn capability_refresh_stays_suppressed_during_auto_build() {
        assert!(!guidance_available(
            true,
            Some(RecoveryDisposition::AwaitCapabilityRefresh)
        ));
        assert!(guidance_available(
            false,
            Some(RecoveryDisposition::AwaitCapabilityRefresh)
        ));
    }

    #[test]
    fn explicit_resume_allows_manual_guidance_but_preserves_auto_build_and_no_retry_gates() {
        assert!(guidance_available(
            false,
            Some(RecoveryDisposition::ExplicitResume)
        ));
        assert!(!guidance_available(
            true,
            Some(RecoveryDisposition::ExplicitResume)
        ));
        assert!(!guidance_available(
            false,
            Some(RecoveryDisposition::DoNotRetry)
        ));
    }
}
