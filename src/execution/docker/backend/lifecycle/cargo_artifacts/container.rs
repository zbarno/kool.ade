use super::store::MAX_ARCHIVE_BYTES;
use super::{CargoArtifactKeyV1, CargoArtifactStore};
mod transfer;
use transfer::discard_cache_target;
pub(super) use transfer::{download_target, invalidate_workspace_outputs};

pub(super) const FINALIZATION_RESERVE: std::time::Duration = std::time::Duration::from_secs(15);

pub(super) fn optional_publication_deadline(
    deadline: tokio::time::Instant,
) -> Option<tokio::time::Instant> {
    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
    (remaining > FINALIZATION_RESERVE).then(|| deadline - FINALIZATION_RESERVE)
}

pub(in crate::execution::docker::backend::lifecycle) async fn restore_if_available(
    backend: &crate::execution::docker::backend::DockerExecutionBackend,
    container_id: &str,
    request: &crate::execution::contract::ExecutionRequestV1,
    snapshot: &crate::execution::docker::sandbox::WorkspaceSnapshot,
    deadline: tokio::time::Instant,
) -> Result<(), crate::execution::errors::ExecutionError> {
    let Some(key) = CargoArtifactKeyV1::for_request(request, snapshot) else {
        return Ok(());
    };
    let started = std::time::Instant::now();
    backend.verify_authorization(&request.authorization_generation)?;
    let store = CargoArtifactStore::app_default();
    let cached = match tokio::time::timeout_at(
        deadline,
        tokio::task::spawn_blocking(move || store.get_reusable(&key)),
    )
    .await
    {
        Ok(Ok(Ok(value))) => value,
        _ => None,
    };
    let Some((archive, exact_source)) = cached else {
        eprintln!(
            "cargo_artifact_cache result=miss rebuild=required bytes=0 elapsed_ms={}",
            started.elapsed().as_millis()
        );
        return Ok(());
    };
    backend.verify_authorization(&request.authorization_generation)?;
    let restored = tokio::time::timeout_at(
        deadline,
        super::super::workspace::extract_gzip_archive(
            backend,
            container_id,
            "/run/koolade-runtime-qa/cargo-target",
            &archive,
            false,
        ),
    )
    .await;
    if restored.is_err() {
        return Err(crate::execution::errors::ExecutionError::new(
            crate::execution::errors::ExecutionErrorKind::WorkerDisconnected,
            "Cargo artifact restore exceeded the execution deadline; retry with a cold cache",
            true,
        ));
    }
    if !matches!(restored, Ok(Ok(()))) {
        discard_cache_target(backend, container_id, deadline).await?;
        eprintln!(
            "cargo_artifact_cache result=fallback reason=restore_failed bytes={}",
            archive.len()
        );
        return Ok(());
    }
    let invalidate = invalidate_workspace_outputs(backend, container_id);
    if !exact_source
        && !matches!(
            tokio::time::timeout_at(deadline, invalidate).await,
            Ok(Ok(()))
        )
    {
        discard_cache_target(backend, container_id, deadline).await?;
        eprintln!("cargo_artifact_cache result=fallback reason=workspace_mtime_refresh_failed");
        return Ok(());
    }
    eprintln!(
        "cargo_artifact_cache result={} bytes={} elapsed_ms={}",
        if exact_source {
            "hit"
        } else {
            "dependency_hit"
        },
        archive.len(),
        started.elapsed().as_millis()
    );
    Ok(())
}

pub(in crate::execution::docker::backend::lifecycle) async fn publish_after_success(
    backend: &crate::execution::docker::backend::DockerExecutionBackend,
    container_id: &str,
    request: &crate::execution::contract::ExecutionRequestV1,
    snapshot: Option<&crate::execution::docker::sandbox::WorkspaceSnapshot>,
    nextest_report: Option<&crate::execution::docker::sandbox::staging::NextestReportObservation>,
) {
    let Some(snapshot) = snapshot else {
        return;
    };
    let Some(key) = CargoArtifactKeyV1::for_request(request, snapshot) else {
        return;
    };
    let started = std::time::Instant::now();
    if backend
        .verify_authorization(&request.authorization_generation)
        .is_err()
    {
        log_publish_issue("authorization_revoked", started);
        return;
    }
    let Some(deadline) = optional_publication_deadline(request_deadline(request)) else {
        log_publish_issue("finalization_reserve", started);
        return;
    };
    let inspected = tokio::time::timeout_at(
        deadline,
        backend.docker.inspect_container(container_id, None),
    )
    .await;
    let container = match inspected {
        Err(_) => {
            log_publish_issue("preflight_timeout", started);
            return;
        }
        Ok(Err(_)) => {
            log_publish_issue("preflight_failed", started);
            return;
        }
        Ok(Ok(container)) => container,
    };
    let staged_target = container
        .config
        .and_then(|config| config.env)
        .is_some_and(|environment| {
            environment
                .iter()
                .any(|variable| variable == "CARGO_TARGET_DIR=/run/koolade-runtime-qa/cargo-target")
        });
    if !staged_target {
        log_publish_issue("target_not_staged", started);
        return;
    }
    let store = CargoArtifactStore::app_default();
    let key_for_check = key.clone();
    if tokio::time::timeout_at(
        deadline.min(tokio::time::Instant::now() + std::time::Duration::from_secs(5)),
        tokio::task::spawn_blocking(move || store.contains_available(&key_for_check)),
    )
    .await
    .is_ok_and(|joined| joined.is_ok_and(|valid| valid.unwrap_or(false)))
    {
        if super::report_handoff::publication_is_active(backend, request) {
            super::report_handoff::register_after_report(&key, snapshot, nextest_report);
        }
        eprintln!(
            "cargo_artifact_cache result=already_published bytes=0 elapsed_ms={}",
            started.elapsed().as_millis()
        );
        return;
    }
    let archive = match tokio::time::timeout_at(
        deadline.min(tokio::time::Instant::now() + std::time::Duration::from_secs(60)),
        download_target(backend, container_id),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Err(_) => {
            log_publish_issue("download_timeout", started);
            return;
        }
        Ok(Err(_)) => {
            log_publish_issue("download_failed", started);
            return;
        }
    };
    if backend
        .verify_authorization(&request.authorization_generation)
        .is_err()
    {
        log_publish_issue("authorization_revoked", started);
        return;
    }
    let cancellation = backend
        .executions
        .lock()
        .ok()
        .and_then(|executions| executions.get(&request.execution_id).cloned())
        .and_then(|execution| {
            execution
                .lock()
                .ok()
                .map(|state| std::sync::Arc::clone(&state.cancellation_requests))
        });
    let Some(cancellation) = cancellation else {
        log_publish_issue("execution_inactive", started);
        return;
    };
    let publication_cancellation = std::sync::Arc::clone(&cancellation);
    let guard_cancellation = std::sync::Arc::clone(&cancellation);
    let poll_cancellation = std::sync::Arc::clone(&cancellation);
    let authorization_verifier = backend.authorization_verifier.clone();
    let authorization_generation = request.authorization_generation.clone();
    let key_for_publish = key.clone();
    let publication_deadline =
        deadline.min(tokio::time::Instant::now() + publication_budget(archive.len() as u64));
    let publication_guard = move || {
        tokio::time::Instant::now() < publication_deadline
            && guard_cancellation.load(std::sync::atomic::Ordering::Acquire) == 0
            && authorization_verifier.as_ref().is_none_or(|verifier| {
                verifier.generation() == authorization_generation
                    && verifier.verify(&authorization_generation).is_ok()
            })
    };
    let publication_poll = move || {
        tokio::time::Instant::now() < publication_deadline
            && poll_cancellation.load(std::sync::atomic::Ordering::Acquire) == 0
    };
    let store = CargoArtifactStore::app_default();
    let published = tokio::time::timeout_at(
        publication_deadline,
        tokio::task::spawn_blocking(move || {
            store
                .put_pair_with_guards(
                    &key_for_publish,
                    &archive,
                    publication_guard,
                    publication_poll,
                )
                .and_then(|_| store.usage_bytes())
                .map(|store_bytes| (archive.len(), store_bytes))
        }),
    )
    .await;
    match published {
        Err(_) => log_publish_issue("publication_timeout", started),
        Ok(Err(_)) => log_publish_issue("publication_worker_failed", started),
        Ok(Ok(Err(_))) => {
            let reason = if tokio::time::Instant::now() >= publication_deadline {
                "publication_deadline_expired"
            } else if publication_cancellation.load(std::sync::atomic::Ordering::Acquire) > 0 {
                "publication_cancelled"
            } else {
                "publication_rejected"
            };
            log_publish_issue(reason, started);
        }
        Ok(Ok(Ok((archive_bytes, store_bytes)))) => {
            if super::report_handoff::publication_is_active(backend, request) {
                super::report_handoff::register_after_report(&key, snapshot, nextest_report);
            }
            eprintln!(
                "cargo_artifact_cache result=published bytes={archive_bytes} store_bytes={store_bytes} storage_limit_bytes={} elapsed_ms={}",
                24_u64 * 1024 * 1024 * 1024,
                started.elapsed().as_millis()
            );
        }
    }
}

fn log_publish_issue(reason: &'static str, started: std::time::Instant) {
    eprintln!(
        "cargo_artifact_cache result=publish_skipped reason={reason} elapsed_ms={}",
        started.elapsed().as_millis()
    );
}

pub(super) fn request_deadline(
    request: &crate::execution::contract::ExecutionRequestV1,
) -> tokio::time::Instant {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64;
    tokio::time::Instant::now()
        + std::time::Duration::from_millis(request.deadline_unix_ms.saturating_sub(now))
}

fn publication_budget(archive_bytes: u64) -> std::time::Duration {
    const BASE_SECONDS: u64 = 60;
    const SECONDS_PER_64_MIB: u64 = 10;
    const CHUNK_BYTES: u64 = 64 * 1024 * 1024;
    const MAX_SECONDS: u64 = 300;
    let chunks = archive_bytes.saturating_add(CHUNK_BYTES - 1) / CHUNK_BYTES;
    std::time::Duration::from_secs(
        BASE_SECONDS
            .saturating_add(chunks.saturating_mul(SECONDS_PER_64_MIB))
            .min(MAX_SECONDS),
    )
}

#[cfg(test)]
mod budget_tests {
    use super::{FINALIZATION_RESERVE, optional_publication_deadline, publication_budget};

    #[test]
    fn bounded_large_archive_receives_size_scaled_budget() {
        assert_eq!(publication_budget(0).as_secs(), 60);
        assert!(publication_budget(2 * 1024 * 1024 * 1024).as_secs() > 60);
        assert!(publication_budget(u64::MAX).as_secs() <= 300);
    }

    #[test]
    fn publication_budget_reserves_finalization_time() {
        let deadline =
            tokio::time::Instant::now() + FINALIZATION_RESERVE + std::time::Duration::from_secs(20);
        let budget = optional_publication_deadline(deadline).expect("budget should remain");

        assert!(deadline.duration_since(budget) >= FINALIZATION_RESERVE);
        assert!(
            budget.duration_since(tokio::time::Instant::now())
                <= std::time::Duration::from_secs(20)
        );
    }

    #[test]
    fn publication_budget_skips_when_reserve_would_be_consumed() {
        let deadline = tokio::time::Instant::now() + FINALIZATION_RESERVE;

        assert!(optional_publication_deadline(deadline).is_none());
    }
}
