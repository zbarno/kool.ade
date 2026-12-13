use super::ResourceBridge;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::{fs, sync::atomic::Ordering};

fn verified_preparation_status(
    status: Option<crate::harness::DependencyPreparationStatus>,
    ecosystem: crate::harness::PackageEcosystem,
) -> bool {
    matches!(
        status,
        Some(crate::harness::DependencyPreparationStatus::Prepared)
    ) || (ecosystem == crate::harness::PackageEcosystem::Cargo
        && status == Some(crate::harness::DependencyPreparationStatus::AlreadyAvailable))
}

#[cfg(test)]
mod tests;

impl ResourceBridge {
    pub(crate) fn validate_dependency_cache_ref(
        &self,
        dependency_request_id: &str,
        cache_ref: &crate::execution::contract::DependencyCacheRefV1,
        project_id: &str,
        target_id: &str,
        target_arch: &str,
    ) -> anyhow::Result<()> {
        let task_id = self
            .task_id
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("dependency cache broker is not task-bound"))?;
        anyhow::ensure!(
            cache_ref.task_id == task_id
                && cache_ref.project_id == project_id
                && cache_ref.target_id == target_id
                && cache_ref.target_arch == target_arch,
            "dependency cache reference is outside the active task, project, or target"
        );
        let requests = self
            .pending_dependency
            .lock()
            .map_err(|_| anyhow::anyhow!("dependency request state is unavailable"))?;
        let request = requests
            .iter()
            .find(|request| request.id == dependency_request_id)
            .ok_or_else(|| anyhow::anyhow!("dependency cache has no matching broker request"))?;
        let expected_ecosystem = match request.need.ecosystem {
            crate::harness::PackageEcosystem::Npm => {
                crate::execution::contract::DependencyCacheEcosystemV1::Npm
            }
            crate::harness::PackageEcosystem::Cargo => {
                crate::execution::contract::DependencyCacheEcosystemV1::Cargo
            }
            crate::harness::PackageEcosystem::Pip => {
                crate::execution::contract::DependencyCacheEcosystemV1::Pip
            }
            crate::harness::PackageEcosystem::Go => {
                crate::execution::contract::DependencyCacheEcosystemV1::Go
            }
            _ => anyhow::bail!("dependency ecosystem has no verified cache adapter"),
        };
        anyhow::ensure!(
            request.task_id == task_id
                && request.status == crate::harness::DependencyRequestStatus::Prepared
                && request.preparation.as_ref().is_some_and(|prep| {
                    verified_preparation_status(prep.status, request.need.ecosystem)
                })
                && request.need.lockfile_identity.as_deref()
                    == Some(cache_ref.resolved_integrity.as_str())
                && expected_ecosystem == cache_ref.ecosystem,
            "dependency cache reference does not match successful request preparation"
        );
        Ok(())
    }

    pub(crate) fn record_dependency_cache_ref(
        &self,
        dependency_request_id: &str,
        cache_ref: crate::execution::contract::DependencyCacheRefV1,
    ) -> anyhow::Result<()> {
        cache_ref.validate()?;
        let mut requests = self
            .pending_dependency
            .lock()
            .map_err(|_| anyhow::anyhow!("dependency request state is unavailable"))?;
        let request = requests
            .iter_mut()
            .find(|request| request.id == dependency_request_id)
            .ok_or_else(|| anyhow::anyhow!("dependency cache request disappeared"))?;
        let preparation = request
            .preparation
            .get_or_insert_with(crate::harness::DependencyPreparationTelemetry::default);
        anyhow::ensure!(
            request.status == crate::harness::DependencyRequestStatus::Prepared
                && verified_preparation_status(preparation.status, request.need.ecosystem)
                && request.need.lockfile_identity.as_deref()
                    == Some(cache_ref.resolved_integrity.as_str()),
            "dependency cache request changed after preparation"
        );
        if let Some(existing) = preparation
            .cache_refs
            .iter()
            .find(|existing| existing.manifest_sha256 == cache_ref.manifest_sha256)
        {
            anyhow::ensure!(
                existing == &cache_ref,
                "dependency cache reference changed after preparation"
            );
        } else {
            anyhow::ensure!(
                preparation.cache_refs.len() < 8
                    && preparation
                        .cache_refs
                        .iter()
                        .map(|cache_ref| cache_ref.size_bytes)
                        .sum::<u64>()
                        .saturating_add(cache_ref.size_bytes)
                        <= crate::harness::resource_bridge::MAX_CACHE_SNAPSHOT_BYTES,
                "dependency cache references exceed the task transfer limit"
            );
            preparation.cache_refs.push(cache_ref);
        }
        let request = request.clone();
        self.progress.send(crate::harness::LiveProgress {
            dependency_requests: vec![request],
            activity: Some("Verified dependency cache was retained for this task".into()),
            ..Default::default()
        })?;
        Ok(())
    }

    pub(crate) fn bind_execution_session(
        &self,
        session: std::sync::Arc<crate::execution::session::ExecutionSession>,
    ) -> anyhow::Result<()> {
        let mut bound = self
            .execution_session
            .lock()
            .map_err(|_| anyhow::anyhow!("execution session binding is unavailable"))?;
        anyhow::ensure!(
            bound.is_none(),
            "resource broker already has an execution session"
        );
        *bound = Some(session);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn cache_snapshot(
        &self,
        task_id: &str,
        ecosystem: crate::execution::contract::DependencyCacheEcosystemV1,
        project_id: &str,
        resolved_integrity: &str,
        target_arch: &str,
        target_id: &str,
    ) -> anyhow::Result<super::super::cache_snapshot::CacheSnapshot> {
        if self
            .task_id
            .as_deref()
            .is_some_and(|bound| bound != task_id)
        {
            anyhow::bail!("cache snapshot task does not match its broker session");
        }
        let root = match ecosystem {
            crate::execution::contract::DependencyCacheEcosystemV1::Npm => self.npm_cache.clone(),
            crate::execution::contract::DependencyCacheEcosystemV1::Cargo => {
                self.cargo_cache.clone()
            }
            crate::execution::contract::DependencyCacheEcosystemV1::Pip => {
                crate::harness::resource_bridge::pip::snapshot_root(
                    &self.pip_cache,
                    resolved_integrity,
                )?
            }
            crate::execution::contract::DependencyCacheEcosystemV1::Go => {
                crate::harness::resource_bridge::go::snapshot_root(
                    &self.go_cache,
                    resolved_integrity,
                )?
            }
        };
        super::super::cache_snapshot::CacheSnapshot::capture(
            &root,
            task_id,
            ecosystem,
            project_id,
            resolved_integrity,
            target_arch,
            target_id,
        )
    }

    pub(crate) fn socket_path(&self) -> &std::path::Path {
        &self.socket
    }

    pub(crate) fn cache_path(&self) -> &std::path::Path {
        &self.cache_dir
    }

    #[cfg(test)]
    pub(crate) fn npm_cache_path(&self) -> &std::path::Path {
        &self.npm_cache
    }

    pub(crate) fn attention_detail(&self) -> Option<String> {
        self.pending_attention.lock().ok()?.clone()
    }

    /// Stop admission and reject completion while any accepted request is unresolved.
    pub(crate) fn close_admission(&self) -> Result<(), &'static str> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut worker = self
            .worker
            .lock()
            .map_err(|_| "Resource broker state is unavailable")?;
        if !self.admission_stop.load(Ordering::Relaxed) {
            let same_socket = std::fs::symlink_metadata(&self.socket).is_ok_and(|metadata| {
                metadata.file_type().is_socket()
                    && (metadata.dev(), metadata.ino()) == self.socket_identity
            });
            if !same_socket || std::fs::remove_file(&self.socket).is_err() {
                self.failed.store(true, Ordering::Relaxed);
            }
            self.admission_stop.store(true, Ordering::Relaxed);
        }
        while worker.as_ref().is_some_and(|worker| !worker.is_finished()) {
            if std::time::Instant::now() >= deadline {
                return Err("Resource broker did not stop accepting requests");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if worker.take().is_some_and(|worker| worker.join().is_err()) {
            self.failed.store(true, Ordering::Relaxed);
        }
        drop(worker);
        loop {
            let mut requests = self
                .requests
                .lock()
                .map_err(|_| "Resource request state is unavailable")?;
            if requests.iter().all(std::thread::JoinHandle::is_finished) {
                if requests.drain(..).any(|request| request.join().is_err()) {
                    self.failed.store(true, Ordering::Relaxed);
                }
                if self.pending_attention.lock().is_err() || self.pending_dependency.lock().is_err()
                {
                    self.failed.store(true, Ordering::Relaxed);
                }
                return if self.failed.load(Ordering::Relaxed) {
                    Err("Resource broker request failed unexpectedly")
                } else {
                    Ok(())
                };
            }
            drop(requests);
            if std::time::Instant::now() >= deadline {
                return Err("A resource request was still in progress when the worker exited");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    pub(crate) fn dependency_request(&self) -> Option<crate::harness::DependencyRequest> {
        self.pending_dependency.lock().ok()?.last().cloned()
    }
}

#[cfg(test)]
impl ResourceBridge {
    pub(crate) fn has_active_request_for_test(&self) -> bool {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .any(|request| !request.is_finished())
    }

    pub(crate) fn inject_panicked_request_for_test(&self) {
        let worker = std::thread::spawn(|| panic!("synthetic broker failure"));
        while !worker.is_finished() {
            std::thread::yield_now();
        }
        self.requests.lock().unwrap().push(worker);
    }

    pub(crate) fn start_with_preparation_hook(
        worktree: &std::path::Path,
        task_id: Option<&str>,
        progress: std::sync::mpsc::Sender<crate::harness::LiveProgress>,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
        hook: std::sync::Arc<dyn Fn() + Send + Sync>,
    ) -> anyhow::Result<Self> {
        Self::start_inner(
            worktree,
            None,
            None,
            task_id,
            progress,
            cancel,
            &crate::persistence::state_root(),
            None,
            None,
            None,
            None,
            Some(hook),
        )
    }
}

impl Drop for ResourceBridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.admission_stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self
            .worker
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = worker.join();
        }
        if let Ok(mut requests) = self.requests.lock() {
            for request in requests.drain(..) {
                let _ = request.join();
            }
        }
        let _ = fs::remove_dir_all(&self.temp);
    }
}
