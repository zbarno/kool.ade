//! Bounded private storage for Cargo target archives and safe isolated restore.

mod container;
mod failure;
mod key;
mod report_handoff;
mod store;
#[cfg(test)]
mod tests;

pub(super) use container::{publish_after_success, restore_if_available};
pub(in crate::execution::docker::backend::lifecycle) use failure::root_package_name;
use key::CargoArtifactKeyV1;
#[cfg(test)]
use key::workspace_fingerprints;
use store::CargoArtifactStore;
#[cfg(test)]
use store::validate_archive;

#[derive(Clone, Copy)]
pub(super) enum FailedCommandEvidence<'a> {
    Implementation { root_package_name: Option<&'a str> },
    VerificationNextest,
}

pub(super) async fn publish_failed_command_dependencies(
    backend: &crate::execution::docker::backend::DockerExecutionBackend,
    execution: &std::sync::Arc<std::sync::Mutex<super::runtime::RuntimeExecution>>,
    container_id: &str,
    request: &crate::execution::contract::ExecutionRequestV1,
    snapshot: &crate::execution::docker::sandbox::WorkspaceSnapshot,
    events: &[crate::execution::contract::ExecutionEventV1],
    evidence: FailedCommandEvidence<'_>,
) {
    use std::sync::atomic::Ordering;
    let evidence_valid = match evidence {
        FailedCommandEvidence::Implementation { root_package_name } => {
            failure::failed_command_can_publish_dependencies(request, root_package_name, events)
        }
        FailedCommandEvidence::VerificationNextest => {
            failure::failed_nextest_can_publish_dependencies(request, events)
        }
    };
    if !evidence_valid {
        return;
    }
    let Some(key) = CargoArtifactKeyV1::for_request(request, snapshot) else {
        return;
    };
    let started = std::time::Instant::now();
    let Some(deadline) =
        container::optional_publication_deadline(container::request_deadline(request))
    else {
        log_dependency_publish_issue("finalization_reserve", started);
        return;
    };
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
    if let FailedCommandEvidence::Implementation {
        root_package_name: Some(root_package_name),
    } = evidence
        && failure::compiled_only_root_package(events, root_package_name)
    {
        let probe_store = CargoArtifactStore::app_default();
        let probe_key = key.clone();
        let probe_deadline =
            deadline.min(tokio::time::Instant::now() + std::time::Duration::from_secs(5));
        let probe = tokio::time::timeout_at(
            probe_deadline,
            tokio::task::spawn_blocking(move || probe_store.has_valid_dependency_layer(&probe_key)),
        )
        .await;
        if probe.is_ok_and(|joined| joined.is_ok_and(|available| available.unwrap_or(false))) {
            log_dependency_publish_issue("valid_dependency_layer_after_root_compile", started);
            return;
        }
    }
    let store = CargoArtifactStore::app_default();
    let lookup_store = store.clone();
    let key_for_check = key.clone();
    if tokio::time::timeout_at(
        deadline.min(tokio::time::Instant::now() + std::time::Duration::from_secs(5)),
        tokio::task::spawn_blocking(move || lookup_store.contains_available_pair(&key_for_check)),
    )
    .await
    .is_ok_and(|joined| joined.is_ok_and(|available| available.unwrap_or(false)))
    {
        eprintln!(
            "cargo_artifact_cache result=already_published_after_failed_command bytes=0 elapsed_ms={}",
            started.elapsed().as_millis()
        );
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
    let poll_cancellation = std::sync::Arc::clone(&cancellation);
    let full_guard = move || {
        tokio::time::Instant::now() < publication_deadline
            && guard_cancellation.load(Ordering::Acquire) == 0
            && authorization_verifier.as_ref().is_none_or(|verifier| {
                verifier.generation() == authorization_generation
                    && verifier.verify(&authorization_generation).is_ok()
            })
    };
    let poll_guard = move || {
        tokio::time::Instant::now() < publication_deadline
            && poll_cancellation.load(Ordering::Acquire) == 0
    };
    let published = tokio::time::timeout_at(
        publication_deadline,
        tokio::task::spawn_blocking(move || {
            store
                .put_dependency_with_guards(&key, &archive, &full_guard, &poll_guard)
                .map(|()| archive.len())
        }),
    )
    .await;
    match published {
        Ok(Ok(Ok(bytes))) => eprintln!(
            "cargo_artifact_cache result=dependency_layer_after_failed_command bytes={bytes} elapsed_ms={}",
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
