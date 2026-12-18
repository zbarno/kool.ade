use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

#[cfg(any(unix, test))]
mod failure_tracker;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct HandoffState {
    commands: Vec<String>,
    stage_out_archive_command: Option<[u8; 32]>,
    #[cfg(any(unix, test))]
    failures: Vec<failure_tracker::FailedTest>,
    #[cfg(any(unix, test))]
    diagnostic_strategy: Option<[u8; 32]>,
    #[cfg(any(unix, test))]
    compiler_failure: Option<failure_tracker::CompilerFailure>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StageOutArchiveFailure {
    pub(crate) command_sha256: [u8; 32],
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

#[cfg(any(unix, test))]
pub(crate) fn record_successful_focused_check(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
) {
    failure_tracker::clear_passed_focused_tests(buffer, command, stdout, stderr);
    if !is_focused_offline_cargo_check(command) {
        return;
    }
    let mut commands = buffer.lock().unwrap_or_else(|error| error.into_inner());
    if commands.commands.len() < 8 && !commands.commands.iter().any(|saved| saved == command) {
        commands.commands.push(command.to_owned());
    }
}

#[cfg(unix)]
pub(crate) fn record_stage_out_archive_outcome(buffer: &Handoff, command: &str, failed: bool) {
    use sha2::Digest as _;
    let command_sha256: [u8; 32] = sha2::Sha256::digest(command.as_bytes()).into();
    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    if failed {
        state.stage_out_archive_command = Some(command_sha256);
    } else if state.stage_out_archive_command == Some(command_sha256)
        || is_cargo_test_or_check_outcome(command)
    {
        state.stage_out_archive_command = None;
    }
}

#[cfg(unix)]
fn is_cargo_test_or_check_outcome(command: &str) -> bool {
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
pub(crate) fn record_failed_focused_test(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
) -> Option<String> {
    failure_tracker::record_failed_focused_test(buffer, command, stdout, stderr)
}

#[cfg(unix)]
pub(crate) fn check_before_focused_test(
    buffer: &Handoff,
    command: &str,
    diagnostic_strategy: Option<&str>,
) -> Option<String> {
    failure_tracker::check_before_command(buffer, command, diagnostic_strategy)
}

#[cfg(unix)]
pub(crate) fn record_successful_source_inspection(buffer: &Handoff, command: &str) {
    failure_tracker::record_successful_source_inspection(buffer, command);
}

#[cfg(any(unix, test))]
fn is_focused_offline_cargo_check(command: &str) -> bool {
    focused_test_filter(command).is_some()
        || matches!(
            command.split(' ').collect::<Vec<_>>().as_slice(),
            ["cargo", "check", "--locked", "--offline", "--tests"]
                | [
                    "cargo",
                    "+1.98.1",
                    "check",
                    "--locked",
                    "--offline",
                    "--tests"
                ]
        )
}

#[cfg(any(unix, test))]
fn focused_test_filter(command: &str) -> Option<&str> {
    focused_test_filter_with_limit(command, 100)
}

#[cfg(any(unix, test))]
fn tracked_test_filter(command: &str) -> Option<&str> {
    focused_test_filter_with_limit(command, 160)
}

#[cfg(any(unix, test))]
fn focused_test_filter_with_limit(command: &str, max_filter_len: usize) -> Option<&str> {
    if !command.is_ascii()
        || command.len() > 320
        || command.trim() != command
        || command.contains([
            '\n', '\r', '\t', ';', '|', '&', '>', '<', '`', '$', '\\', '\'',
        ])
        || command.contains("  ")
    {
        return None;
    }
    let words = command.split(' ').collect::<Vec<_>>();
    match words.as_slice() {
        ["cargo", "test", "--locked", "--offline", "--lib", filter]
        | [
            "cargo",
            "+1.98.1",
            "test",
            "--locked",
            "--offline",
            "--lib",
            filter,
        ] if safe_test_filter(filter, max_filter_len) => Some(filter),
        _ => None,
    }
}

#[cfg(any(unix, test))]
fn safe_test_filter(filter: &str, max_len: usize) -> bool {
    !filter.is_empty()
        && filter.len() <= max_len
        && (filter.contains('_') || filter.contains("::"))
        && filter.split("::").all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
        && crate::harness::safe_activity_text(filter) == filter
        && !contains_token_marker(filter)
        && filter
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b':')
}

#[cfg(any(unix, test))]
fn contains_token_marker(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    [
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "aiza",
        "ya29.",
        "sk-",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
        || (value.len() >= 48 && value.starts_with("eyJ") && value.matches('.').count() >= 2)
}
