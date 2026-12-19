use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

#[cfg(any(unix, test))]
mod command;
#[cfg(any(unix, test))]
mod failure_tracker;
#[cfg(test)]
use command::focused_test_filter;
#[cfg(any(unix, test))]
use command::{is_focused_offline_cargo_check, tracked_test_filter};
#[cfg(any(unix, test))]
pub(crate) use failure_tracker::FailureEvidence;
#[cfg(test)]
mod legacy;
#[cfg(unix)]
mod session_retry;
#[cfg(test)]
pub(crate) use legacy::{
    check_before_focused_test, record_failed_focused_test_with_strategy_digest,
    record_stage_out_archive_outcome, record_successful_focused_check,
    record_successful_source_inspection,
};
#[cfg(unix)]
pub(crate) use session_retry::{
    activate_changed_source_retry_session, arm_changed_source_retry,
    changed_source_retry_session_is_active, check_before_focused_test_for_session,
    clear_changed_source_retry_for_session, deactivate_changed_source_retry_session,
    expire_changed_source_retry_for_session, reconcile_focused_test_passes_for_session,
    record_failed_focused_test_with_source,
    record_failed_focused_test_with_strategy_digest_for_session,
    record_stage_out_archive_outcome_for_session, record_successful_focused_check_for_session,
    record_successful_source_inspection_for_session,
};

#[cfg(test)]
pub(crate) fn reconcile_focused_test_passes(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
) {
    failure_tracker::clear_passed_focused_tests(buffer, command, stdout, stderr);
}

#[cfg(test)]
pub(crate) fn test_focused_failure_snapshot(
    buffer: &Handoff,
) -> Vec<(String, u8, Option<[u8; 32]>)> {
    failure_tracker::test_focused_failure_snapshot(buffer)
}

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct HandoffState {
    commands: Vec<String>,
    stage_out_archive_command: Option<[u8; 32]>,
    focused_libtest_deferral: Option<[u8; 32]>,
    // Execution-local membership lets a full run reconcile cases after tracker eviction.
    focused_libtest_deferred_names: Option<Vec<String>>,
    focused_libtest_deferral_generation: u64,
    #[cfg(any(unix, test))]
    active_bridge_session_id: Option<String>,
    #[cfg(any(unix, test))]
    failures: Vec<failure_tracker::FailedTest>,
    #[cfg(any(unix, test))]
    compiler_failure: Option<failure_tracker::CompilerFailure>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StageOutArchiveFailure {
    pub(crate) command_sha256: [u8; 32],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FocusedLibtestDeferral {
    pub(crate) names_sha256: [u8; 32],
}

pub(crate) type Handoff = Arc<Mutex<HandoffState>>;

#[derive(Clone)]
struct ActiveHandoff {
    #[cfg(unix)]
    workspace: String,
    commands: Handoff,
}

thread_local! {
    static ACTIVE: RefCell<Option<ActiveHandoff>> = const { RefCell::new(None) };
}

pub(crate) struct CheckHandoffGuard {
    active: ActiveHandoff,
    previous: Option<ActiveHandoff>,
    _not_send: PhantomData<Rc<()>>,
}

impl CheckHandoffGuard {
    pub(crate) fn begin(workspace: &str) -> Self {
        #[cfg(not(unix))]
        let _ = workspace;
        let active = ActiveHandoff {
            #[cfg(unix)]
            workspace: workspace.to_owned(),
            commands: Arc::new(Mutex::new(HandoffState::default())),
        };
        let previous = ACTIVE.with(|slot| slot.replace(Some(active.clone())));
        Self {
            active,
            previous,
            _not_send: PhantomData,
        }
    }

    pub(crate) fn commands(&self) -> Vec<String> {
        self.active
            .commands
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .commands
            .clone()
    }

    pub(crate) fn take_stage_out_archive_failure(&self) -> Option<StageOutArchiveFailure> {
        self.active
            .commands
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .stage_out_archive_command
            .take()
            .map(|command_sha256| StageOutArchiveFailure { command_sha256 })
    }

    pub(crate) fn take_focused_libtest_deferral(&self) -> Option<FocusedLibtestDeferral> {
        self.active
            .commands
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .focused_libtest_deferral
            .take()
            .map(|names_sha256| FocusedLibtestDeferral { names_sha256 })
    }

    #[cfg(test)]
    pub(crate) fn record_successful_command(&self, command: &str) {
        record_successful_focused_check(&self.active.commands, command, "", "");
    }

    #[cfg(unix)]
    pub(crate) fn bridge_buffer(workspace: &str) -> Option<Handoff> {
        ACTIVE.with(|slot| {
            slot.borrow()
                .as_ref()
                .filter(|active| active.workspace == workspace)
                .map(|active| active.commands.clone())
        })
    }
}

impl Drop for CheckHandoffGuard {
    fn drop(&mut self) {
        ACTIVE.with(|slot| {
            let mut active = slot.borrow_mut();
            let matches_guard = active
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(&current.commands, &self.active.commands));
            if matches_guard {
                *active = self.previous.take();
            }
        });
    }
}

pub(super) fn is_cargo_test_or_check_outcome(command: &str) -> bool {
    let mut words = command.split_whitespace();
    if words.next() != Some("cargo") {
        return false;
    }
    let Some(command_or_toolchain) = words.next() else {
        return false;
    };
    let subcommand = if command_or_toolchain.starts_with('+') {
        words.next()
    } else {
        Some(command_or_toolchain)
    };
    matches!(subcommand, Some("test") | Some("check"))
}

#[cfg(any(unix, test))]
pub(crate) fn focused_diagnostic_strategy_digest(strategy: Option<&str>) -> Option<[u8; 32]> {
    strategy.and_then(failure_tracker::strategy_digest)
}
