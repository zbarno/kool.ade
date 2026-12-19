use std::collections::VecDeque;

use sha2::Digest;

const RECENT_FAILURE_LIMIT: usize = 16;

#[derive(Default)]
pub(super) struct Tracker {
    recent: VecDeque<Entry>,
    strategy_to_deliver: Option<[u8; 32]>,
}

struct Entry {
    failure: [u8; 32],
    strategy_applied: bool,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Observation {
    pub(super) change_strategy: bool,
    pub(super) pause: bool,
}

impl Tracker {
    pub(super) fn observe(&mut self, failure: Option<&str>) -> Observation {
        let Some(failure) = failure else {
            self.reset();
            return Observation::default();
        };
        let failure: [u8; 32] = sha2::Sha256::digest(failure.as_bytes()).into();
        let Some(position) = self
            .recent
            .iter()
            .position(|entry| entry.failure == failure)
        else {
            if self.recent.len() == RECENT_FAILURE_LIMIT {
                self.recent.pop_front();
            }
            self.recent.push_back(Entry {
                failure,
                strategy_applied: false,
            });
            return Observation::default();
        };
        let Some(entry) = self.recent.remove(position) else {
            return Observation::default();
        };
        if entry.strategy_applied {
            self.recent.push_back(entry);
            return Observation {
                change_strategy: false,
                pause: true,
            };
        }
        self.recent.push_back(entry);
        self.strategy_to_deliver = Some(failure);
        Observation {
            change_strategy: true,
            pause: false,
        }
    }

    pub(super) fn mark_strategy_applied(&mut self) {
        let Some(failure) = self.strategy_to_deliver.take() else {
            return;
        };
        if let Some(entry) = self
            .recent
            .iter_mut()
            .find(|entry| entry.failure == failure)
        {
            entry.strategy_applied = true;
        }
    }

    fn reset(&mut self) {
        self.recent.clear();
        self.strategy_to_deliver = None;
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
