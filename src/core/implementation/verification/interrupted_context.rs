use super::correction_context::opaque_saved_context;

pub(super) const FRESH_ATTEMPT_DETAIL: &str =
    "Starting a fresh attempt budget; previous work and evidence are preserved.";
const MAX_BYTES: usize = 3_000;

fn is_fresh_attempt_detail(detail: &str) -> bool {
    if detail == FRESH_ATTEMPT_DETAIL {
        return true;
    }
    let Some((filename, wrapped)) = detail
        .strip_prefix("Resume accepted; the previous failure is preserved in ")
        .and_then(|detail| detail.split_once("\nPrevious failure detail:\n"))
    else {
        return false;
    };
    let Some(timestamp) = filename.strip_suffix("-resume-context.txt.") else {
        return false;
    };
    timestamp.parse::<i64>().is_ok() && wrapped == FRESH_ATTEMPT_DETAIL
}

fn bounded_opaque(input: &str) -> Option<String> {
    let saved = opaque_saved_context(input)?;
    let safe = crate::error::redact_secrets(saved);
    Some(crate::core::context_build::clip_bytes(&safe, MAX_BYTES))
}

pub(super) fn prepare(state: &mut crate::core::implementation::Implementation) -> String {
    let is_fresh_attempt = is_fresh_attempt_detail(&state.detail);
    let saved = if let Some(context) = opaque_saved_context(&state.detail) {
        bounded_opaque(context)
    } else if is_fresh_attempt {
        state
            .interrupted_correction_context
            .as_deref()
            .and_then(bounded_opaque)
    } else {
        None
    };
    state.interrupted_correction_context = saved.clone();

    let mut prior_failure = super::super::resume_failure_context(&state.detail);
    let prior_failure = if is_fresh_attempt && let Some(context) = saved {
        if !prior_failure.trim().is_empty() {
            prior_failure.push_str("\n\n");
        }
        prior_failure.push_str(&context);
        crate::core::context_build::clip(&prior_failure, 4_000)
    } else {
        prior_failure
    };
    state.detail = FRESH_ATTEMPT_DETAIL.into();
    prior_failure
}

pub(super) fn clear(state: &mut crate::core::implementation::Implementation) {
    state.interrupted_correction_context = None;
}
