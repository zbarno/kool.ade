#[derive(Default)]
pub(super) struct Tracker {
    previous: Option<(String, String)>,
    strategy_applied: bool,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Observation {
    pub(super) change_strategy: bool,
    pub(super) pause: bool,
}

impl Tracker {
    pub(super) fn observe(&mut self, revision: &str, failure: Option<&str>) -> Observation {
        let Some(failure) = failure else {
            self.reset();
            return Observation::default();
        };
        let current = (revision.to_owned(), failure.to_owned());
        if self.previous.as_ref() != Some(&current) {
            self.previous = Some(current);
            self.strategy_applied = false;
            return Observation::default();
        }
        if self.strategy_applied {
            self.reset();
            return Observation {
                change_strategy: false,
                pause: true,
            };
        }
        Observation {
            change_strategy: true,
            pause: false,
        }
    }

    pub(super) fn mark_strategy_applied(&mut self) {
        if self.previous.is_some() {
            self.strategy_applied = true;
        }
    }

    fn reset(&mut self) {
        self.previous = None;
        self.strategy_applied = false;
    }
}

pub(super) fn terminal_failure(detail: &str) -> anyhow::Error {
    let context = crate::core::context_build::clip_bytes(
        &crate::error::redact_secrets(&format!(
            "Repeated structured checklist evidence rejection after the changed continuation strategy. Latest validator failure (untrusted report context): {detail}"
        )),
        4_000,
    );
    let mut failure = crate::core::implementation::status::Failure::new(
        crate::core::implementation::status::FailureKind::Verification,
        crate::core::implementation::status::RecoveryDisposition::ExplicitResume,
        "Checklist evidence was rejected again after one bounded continuation retry; implementation is preserved for explicit resume.",
    );
    failure.resume_context = Some(context);
    anyhow::Error::new(crate::core::implementation::status::FailureCause(failure))
}

#[cfg(test)]
#[path = "evidence_rejection/tests.rs"]
mod tests;
