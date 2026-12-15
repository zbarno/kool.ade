//! Bounded private storage for Cargo target archives and safe isolated restore.

mod container;
mod key;
mod store;
#[cfg(test)]
mod tests;

pub(super) use container::{publish_after_success, restore_if_available};
use key::CargoArtifactKeyV1;
#[cfg(test)]
use key::workspace_fingerprints;
use store::CargoArtifactStore;
#[cfg(test)]
use store::validate_archive;

pub(super) fn focused_implementation_cargo_test(
    request: &crate::execution::contract::ExecutionRequestV1,
    snapshot: &crate::execution::docker::sandbox::WorkspaceSnapshot,
) -> bool {
    use crate::execution::contract::ExecutionModeV1;
    if request.mode != ExecutionModeV1::Implementation
        || CargoArtifactKeyV1::for_request(request, snapshot).is_none()
    {
        return false;
    }
    request
        .stdin
        .as_deref()
        .is_some_and(is_focused_cargo_test_script)
}

fn is_focused_cargo_test_script(script: &str) -> bool {
    let command = [
        "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=1; /bin/sh -c '",
        "export KOOLADE_TASK_REPOSITORY=/workspace; /bin/sh -c '",
    ]
    .iter()
    .find_map(|prefix| script.strip_prefix(prefix)?.strip_suffix('\''))
    .unwrap_or(script);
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

pub(super) fn has_failed_test_summary(
    events: &[crate::execution::contract::ExecutionEventV1],
) -> bool {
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

pub(super) async fn publish_failed_test_dependencies(
    backend: &crate::execution::docker::backend::DockerExecutionBackend,
    execution: &std::sync::Arc<std::sync::Mutex<super::runtime::RuntimeExecution>>,
    container_id: &str,
    request: &crate::execution::contract::ExecutionRequestV1,
    snapshot: &crate::execution::docker::sandbox::WorkspaceSnapshot,
) {
    use std::sync::atomic::Ordering;
    if !focused_implementation_cargo_test(request, snapshot) {
        return;
    }
    let Some(key) = CargoArtifactKeyV1::for_request(request, snapshot) else {
        return;
    };
    let started = std::time::Instant::now();
    let deadline = container::request_deadline(request);
    if backend
        .verify_authorization(&request.authorization_generation)
        .is_err()
        || tokio::time::Instant::now() >= deadline
    {
        log_dependency_publish_issue("authorization_or_deadline", started);
        return;
    }
    let cancellation = execution
        .lock()
        .ok()
        .map(|state| std::sync::Arc::clone(&state.cancellation_requests));
    let Some(cancellation) = cancellation else {
        log_dependency_publish_issue("execution_state_unavailable", started);
        return;
    };
    if cancellation.load(Ordering::Acquire) > 0 {
        log_dependency_publish_issue("cancelled", started);
        return;
    }
    let inspected = tokio::time::timeout_at(
        deadline,
        backend.docker.inspect_container(container_id, None),
    )
    .await;
    let staged_target = inspected
        .ok()
        .and_then(Result::ok)
        .and_then(|container| container.config)
        .and_then(|config| config.env)
        .is_some_and(|environment| {
            environment
                .iter()
                .any(|value| value == "CARGO_TARGET_DIR=/run/koolade-runtime-qa/cargo-target")
        });
    if !staged_target {
        log_dependency_publish_issue("target_unavailable", started);
        return;
    }
    let maintenance_deadline =
        deadline.min(tokio::time::Instant::now() + std::time::Duration::from_secs(30));
    if !matches!(
        tokio::time::timeout_at(
            maintenance_deadline,
            container::invalidate_workspace_outputs(backend, container_id),
        )
        .await,
        Ok(Ok(()))
    ) {
        log_dependency_publish_issue("workspace_cleanup_failed", started);
        return;
    }
    if backend
        .verify_authorization(&request.authorization_generation)
        .is_err()
        || tokio::time::Instant::now() >= deadline
        || cancellation.load(Ordering::Acquire) > 0
    {
        log_dependency_publish_issue("authorization_deadline_or_cancelled", started);
        return;
    }
    let archive = match tokio::time::timeout_at(
        deadline.min(tokio::time::Instant::now() + std::time::Duration::from_secs(60)),
        container::download_target(backend, container_id),
    )
    .await
    {
        Ok(Ok(archive)) => archive,
        Err(_) => {
            log_dependency_publish_issue("snapshot_timeout", started);
            return;
        }
        Ok(Err(_)) => {
            log_dependency_publish_issue("snapshot_failed", started);
            return;
        }
    };
    let publication_deadline =
        deadline.min(tokio::time::Instant::now() + std::time::Duration::from_secs(60));
    let authorization_verifier = backend.authorization_verifier.clone();
    let authorization_generation = request.authorization_generation.clone();
    let guard_cancellation = std::sync::Arc::clone(&cancellation);
    let guard = move || {
        tokio::time::Instant::now() < publication_deadline
            && guard_cancellation.load(Ordering::Acquire) == 0
            && authorization_verifier.as_ref().is_none_or(|verifier| {
                verifier.generation() == authorization_generation
                    && verifier.verify(&authorization_generation).is_ok()
            })
    };
    let store = CargoArtifactStore::app_default();
    let published = tokio::time::timeout_at(
        publication_deadline,
        tokio::task::spawn_blocking(move || {
            store
                .put_dependency_with_guard(&key, &archive, guard)
                .map(|()| archive.len())
        }),
    )
    .await;
    match published {
        Ok(Ok(Ok(bytes))) => eprintln!(
            "cargo_artifact_cache result=dependency_layer_after_test_failure bytes={bytes} elapsed_ms={}",
            started.elapsed().as_millis()
        ),
        Err(_) => log_dependency_publish_issue("publication_timeout", started),
        Ok(Err(_)) => log_dependency_publish_issue("publication_worker_failed", started),
        Ok(Ok(Err(_))) => log_dependency_publish_issue("publication_rejected", started),
    }
}

fn log_dependency_publish_issue(reason: &'static str, started: std::time::Instant) {
    eprintln!(
        "cargo_artifact_cache result=dependency_publish_skipped reason={reason} elapsed_ms={}",
        started.elapsed().as_millis()
    );
}

#[cfg(test)]
mod dependency_layer_tests {
    use super::{is_focused_cargo_test_script, output_has_failed_test_summary};

    #[test]
    fn only_bounded_focused_lib_tests_are_eligible() {
        assert!(is_focused_cargo_test_script(
            "cargo +1.98.1 test --locked --offline --lib focused_test"
        ));
        assert!(is_focused_cargo_test_script(
            "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=1; /bin/sh -c 'cargo test --locked --lib focused_test'"
        ));
        assert!(!is_focused_cargo_test_script("cargo test --locked --lib"));
        assert!(!is_focused_cargo_test_script(
            "cargo check --locked --tests"
        ));
        assert!(!is_focused_cargo_test_script(
            "cargo test --locked --lib focused; touch /tmp/x"
        ));
    }

    #[test]
    fn only_a_failed_rust_test_harness_summary_qualifies() {
        assert!(output_has_failed_test_summary(
            "test result: FAILED. 1 failed; 0 ignored\n"
        ));
        assert!(!output_has_failed_test_summary(
            "error: could not compile package\n"
        ));
        assert!(!output_has_failed_test_summary(
            "test result: ok. 0 failed\n"
        ));
    }
}
