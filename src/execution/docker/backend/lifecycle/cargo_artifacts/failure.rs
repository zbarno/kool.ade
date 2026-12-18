//! Narrow recognition of dependency-reusable Rust failures.

use std::io::Read;

const MAX_ROOT_CARGO_MANIFEST_BYTES: u64 = 1024 * 1024;

fn is_focused_cargo_test_script(script: &str) -> bool {
    let command = cargo_command_from_script(script);
    is_focused_cargo_test_command(command)
}

fn is_focused_cargo_test_command(command: &str) -> bool {
    let words = command.split_ascii_whitespace().collect::<Vec<_>>();
    let mut index = 1;
    if words.get(index) == Some(&"+1.98.1") {
        index += 1;
    }
    if words.first() != Some(&"cargo") || words.get(index) != Some(&"test") {
        return false;
    }
    index += 1;
    if words.get(index) != Some(&"--locked") {
        return false;
    }
    index += 1;
    if words.get(index) == Some(&"--offline") {
        index += 1;
    }
    if words.get(index) != Some(&"--lib") || words.len() != index + 2 {
        return false;
    }
    let filter = words[index + 1];
    !filter.is_empty()
        && filter
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':'))
}

fn is_locked_offline_workspace_check_script(script: &str) -> bool {
    let command = cargo_command_from_script(script);
    let words = command.split_ascii_whitespace().collect::<Vec<_>>();
    let mut index = 1;
    if words.get(index) == Some(&"+1.98.1") {
        index += 1;
    }
    if words.first() != Some(&"cargo") || words.get(index) != Some(&"check") {
        return false;
    }
    index += 1;
    words.get(index..) == Some(["--locked", "--offline", "--tests"].as_slice())
}

pub(super) fn failed_command_can_publish_dependencies(
    request: &crate::execution::contract::ExecutionRequestV1,
    root_package_name: Option<&str>,
    events: &[crate::execution::contract::ExecutionEventV1],
) -> bool {
    use crate::execution::contract::ExecutionModeV1;
    if request.mode != ExecutionModeV1::Implementation || !has_approved_cargo_reference(request) {
        return false;
    }
    let Some(script) = request.stdin.as_deref() else {
        return false;
    };
    let compiler_error =
        root_package_name.is_some_and(|name| has_workspace_compiler_error(events, name));
    (is_focused_cargo_test_script(script) && (has_failed_test_summary(events) || compiler_error))
        || (is_locked_offline_workspace_check_script(script) && compiler_error)
}

pub(super) fn compiled_only_root_package(
    events: &[crate::execution::contract::ExecutionEventV1],
    root_package_name: &str,
) -> bool {
    use crate::execution::contract::ExecutionEventKindV1 as Event;
    let stderr = events
        .iter()
        .filter_map(|event| match &event.event {
            Event::Stderr { chunk } => Some(chunk.as_str()),
            _ => None,
        })
        .collect::<String>();
    let mut compiling = stderr.lines().filter_map(|line| {
        line.strip_prefix("   Compiling ")
            .or_else(|| line.strip_prefix("Compiling "))
            .and_then(|line| line.split_once(" v"))
            .map(|(name, _)| name)
    });
    let Some(first) = compiling.next() else {
        return false;
    };
    first == root_package_name && compiling.all(|name| name == root_package_name)
}

pub(super) fn failed_nextest_can_publish_dependencies(
    request: &crate::execution::contract::ExecutionRequestV1,
    events: &[crate::execution::contract::ExecutionEventV1],
) -> bool {
    use crate::execution::contract::{ExecutionEventKindV1 as Event, ExecutionModeV1};
    const NEXT_TEST: &str = "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast";
    if request.mode != ExecutionModeV1::Verification
        || request.argv.as_slice() != ["sh", "-s"]
        || request.stdin.as_deref() != Some(NEXT_TEST)
        || !has_approved_cargo_reference(request)
    {
        return false;
    }
    let output = events
        .iter()
        .filter_map(|event| match &event.event {
            Event::Stderr { chunk } => Some(chunk.as_str()),
            _ => None,
        })
        .collect::<String>();
    output.lines().any(|line| {
        let Some(summary) = line.trim().strip_prefix("Summary [") else {
            return false;
        };
        let Some((_, counts)) = summary.split_once("] ") else {
            return false;
        };
        let Some((run, _)) = counts.split_once(" tests run:") else {
            return false;
        };
        run.parse::<u32>().is_ok_and(|count| count > 0)
            && counts
                .split(',')
                .filter_map(|part| {
                    let mut fields = part.split_ascii_whitespace();
                    let count = fields.next()?.parse::<u32>().ok()?;
                    (fields.next()? == "failed" && fields.next().is_none()).then_some(count)
                })
                .any(|count| count > 0)
    })
}

fn cargo_command_from_script(script: &str) -> &str {
    [
        "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=1; /bin/sh -c '",
        "export KOOLADE_TASK_REPOSITORY=/workspace; /bin/sh -c '",
    ]
    .iter()
    .find_map(|prefix| script.strip_prefix(prefix)?.strip_suffix('\''))
    .unwrap_or(script)
}

fn has_approved_cargo_reference(request: &crate::execution::contract::ExecutionRequestV1) -> bool {
    use crate::execution::contract::DependencyCacheEcosystemV1::Cargo;
    !request.dependency_cache_refs.is_empty()
        && request.dependency_cache_refs.iter().all(|reference| {
            reference.validate().is_ok()
                && reference.project_id == request.project_id
                && reference.task_id == request.task_id
                && reference.target_id == request.target.target_id
        })
        && request
            .dependency_cache_refs
            .iter()
            .any(|reference| reference.ecosystem == Cargo)
}

pub(in crate::execution::docker::backend::lifecycle) fn root_package_name(
    request: &crate::execution::contract::ExecutionRequestV1,
    snapshot: &crate::execution::docker::sandbox::WorkspaceSnapshot,
) -> Option<String> {
    use crate::execution::contract::ExecutionModeV1;
    if request.mode != ExecutionModeV1::Implementation || !has_approved_cargo_reference(request) {
        return None;
    }
    let script = request.stdin.as_deref()?;
    if !is_focused_cargo_test_script(script) && !is_locked_offline_workspace_check_script(script) {
        return None;
    }
    let mut archive = tar::Archive::new(snapshot.archive.as_slice());
    let mut package_name = None;
    for entry in archive.entries().ok()? {
        let entry = entry.ok()?;
        let is_root_manifest = {
            let path = entry.path().ok()?;
            path.as_ref() == std::path::Path::new("Cargo.toml")
        };
        if !is_root_manifest {
            continue;
        }
        if package_name.is_some() {
            return None;
        }
        let size = entry.size();
        if size > MAX_ROOT_CARGO_MANIFEST_BYTES {
            return None;
        }
        let mut contents = String::with_capacity(size as usize);
        entry
            .take(MAX_ROOT_CARGO_MANIFEST_BYTES + 1)
            .read_to_string(&mut contents)
            .ok()?;
        if contents.len() as u64 != size {
            return None;
        }
        let manifest = contents.parse::<toml_edit::DocumentMut>().ok()?;
        package_name = manifest
            .get("package")?
            .get("name")?
            .as_str()
            .filter(|name| !name.is_empty())
            .map(str::to_owned);
    }
    package_name
}

fn has_failed_test_summary(events: &[crate::execution::contract::ExecutionEventV1]) -> bool {
    let output = events
        .iter()
        .filter_map(|event| match &event.event {
            crate::execution::contract::ExecutionEventKindV1::Stdout { chunk } => {
                Some(chunk.as_str())
            }
            _ => None,
        })
        .collect::<String>();
    output_has_failed_test_summary(&output)
}

fn output_has_failed_test_summary(output: &str) -> bool {
    output
        .lines()
        .any(|line| line.trim_start().starts_with("test result: FAILED."))
}

pub(super) fn has_workspace_compiler_error(
    events: &[crate::execution::contract::ExecutionEventV1],
    root_package_name: &str,
) -> bool {
    use crate::execution::contract::ExecutionEventKindV1 as Event;
    let stderr = events
        .iter()
        .filter_map(|event| match &event.event {
            Event::Stderr { chunk } => Some(chunk.as_str()),
            _ => None,
        })
        .collect::<String>();
    let lines = stderr.lines().collect::<Vec<_>>();
    let diagnostics = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| rustc_error_code(line).map(|_| index))
        .collect::<Vec<_>>();
    let all_errors_are_in_workspace = !diagnostics.is_empty()
        && diagnostics.iter().enumerate().all(|(index, diagnostic)| {
            let end = diagnostics.get(index + 1).copied().unwrap_or(lines.len());
            lines
                .get(diagnostic + 1)
                .filter(|_| diagnostic + 1 < end)
                .is_some_and(|line| is_workspace_location(line))
        });
    let package_marker = format!("error: could not compile `{root_package_name}` ");
    let has_root_target_summary = lines
        .iter()
        .any(|line| is_root_target_summary(line, &package_marker));
    let has_only_expected_error_lines =
        lines
            .iter()
            .filter(|line| line.starts_with("error:"))
            .all(|line| {
                line.starts_with("error: aborting due to ")
                    || is_root_target_summary(line, &package_marker)
            });
    let disqualifying = [
        "failed to run custom build command",
        "failed to download",
        "could not download",
        "download of `",
        "failed to get",
        "failed to load source",
        "No space left on device",
        "out of memory",
        "memory allocation",
        "rustc interrupted",
        "interrupted",
        "timed out",
        "unexpectedly panicked",
        "internal compiler error",
        "signal:",
        "SIGKILL",
        "oom-kill",
        "Killed",
    ];
    all_errors_are_in_workspace
        && has_root_target_summary
        && has_only_expected_error_lines
        && !disqualifying.iter().any(|marker| stderr.contains(marker))
}

fn rustc_error_code(line: &str) -> Option<&str> {
    let suffix = line.strip_prefix("error[E")?;
    let (code, _) = suffix.split_once("]: ")?;
    (code.len() == 4 && code.bytes().all(|byte| byte.is_ascii_digit())).then_some(code)
}

fn is_root_target_summary(line: &str, package_marker: &str) -> bool {
    line.strip_prefix(package_marker).is_some_and(|target| {
        [
            "(lib)",
            "(lib test)",
            "(bin ",
            "(test ",
            "(example ",
            "(bench ",
        ]
        .iter()
        .any(|prefix| target.starts_with(prefix))
    })
}

fn is_workspace_location(line: &str) -> bool {
    let Some(location) = line.trim_start().strip_prefix("--> ") else {
        return false;
    };
    let Some((path, line_column)) = location.split_once(':') else {
        return false;
    };
    let Some((line, column)) = line_column.split_once(':') else {
        return false;
    };
    if line.is_empty()
        || column.is_empty()
        || !line.bytes().all(|byte| byte.is_ascii_digit())
        || !column.bytes().all(|byte| byte.is_ascii_digit())
    {
        return false;
    }
    let path = std::path::Path::new(path);
    let in_source_tree = ["src", "tests", "examples", "benches"]
        .iter()
        .any(|prefix| path.starts_with(std::path::Path::new(prefix)));
    in_source_tree
        && path
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
}

#[cfg(test)]
#[path = "failure/tests.rs"]
mod tests;
