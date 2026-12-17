use super::{ResourceBridge, verified_preparation_status};

impl ResourceBridge {
    pub(crate) fn record_dependency_cache_ref(
        &self,
        dependency_request_id: &str,
        cache_ref: crate::execution::contract::DependencyCacheRefV1,
    ) -> anyhow::Result<()> {
        cache_ref.validate()?;
        let request = {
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
            let supported_cargo_restore = request.need.ecosystem
                == crate::harness::PackageEcosystem::Cargo
                && request.need.kind == crate::harness::DependencyKind::ExistingRestore
                && request.need.package.is_none()
                && request.need.version.is_none()
                && request.need.command == "cargo fetch --locked --offline"
                && request.need.introduced_packages.is_empty()
                && request.need.lockfile_identity.is_some();
            if supported_cargo_restore && !preparation.cache_refs.is_empty() {
                anyhow::ensure!(
                    preparation.cache_refs.contains(&cache_ref),
                    "retained Cargo cache reference changed after preparation"
                );
            } else if supported_cargo_restore {
                anyhow::ensure!(
                    self.issued_cache_refs
                        .lock()
                        .map_err(|_| anyhow::anyhow!(
                            "issued cache reference state is unavailable"
                        ))?
                        .get(dependency_request_id)
                        == Some(&cache_ref),
                    "fresh Cargo cache reference was not issued for this broker request"
                );
            }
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
                preparation.cache_refs.push(cache_ref.clone());
            }
            request.clone()
        };
        if request.need.ecosystem == crate::harness::PackageEcosystem::Cargo
            && request.need.kind == crate::harness::DependencyKind::ExistingRestore
            && request.need.package.is_none()
            && request.need.version.is_none()
            && request.need.command == "cargo fetch --locked --offline"
            && request.need.introduced_packages.is_empty()
            && request.need.lockfile_identity.is_some()
        {
            let session = self
                .execution_session
                .lock()
                .map_err(|_| anyhow::anyhow!("execution session binding is unavailable"))?
                .clone()
                .ok_or_else(|| {
                    anyhow::anyhow!("automatic dependency cache has no execution session")
                })?;
            anyhow::ensure!(
                session.verify_authorization().is_ok()
                    && cache_ref.task_id == request.task_id
                    && cache_ref.project_id == session.workspace().project_id
                    && cache_ref.target_id == session.target_id()
                    && Some(cache_ref.target_arch.as_str())
                        == session.cache_target_arch().as_deref(),
                "automatic dependency cache reference is outside the active execution binding"
            );
            let store = crate::execution::DependencyCacheSnapshotStore::new(
                crate::persistence::state_root().join("runtime-qa-dependency-caches"),
            );
            let expected_revision = self
                .restore_receipt_revisions
                .lock()
                .map_err(|_| anyhow::anyhow!("dependency receipt revision state is unavailable"))?
                .get(&request.id)
                .copied()
                .ok_or_else(|| {
                    anyhow::anyhow!("dependency restore decision is no longer current")
                })?;
            let written_revision =
                if request.decision == crate::harness::DependencyDecision::AutoAuthorize {
                    store.record_automatic_cargo_restore(
                        &request,
                        &session.workspace().project_id,
                        &cache_ref,
                        expected_revision,
                    )?
                } else {
                    store.advance_transfer_revision(
                        &request.task_id,
                        &session.workspace().project_id,
                        &request.need,
                        expected_revision,
                    )?
                }
                .ok_or_else(|| {
                    anyhow::anyhow!("a newer dependency decision superseded this cache transfer")
                })?;
            self.restore_receipt_revisions
                .lock()
                .map_err(|_| anyhow::anyhow!("dependency receipt revision state is unavailable"))?
                .insert(request.id.clone(), written_revision);
        }
        if request.need.ecosystem == crate::harness::PackageEcosystem::Cargo {
            let mut issued = self
                .issued_cache_refs
                .lock()
                .map_err(|_| anyhow::anyhow!("issued cache reference state is unavailable"))?;
            if issued.get(&request.id) == Some(&cache_ref) {
                issued.remove(&request.id);
            }
        }
        self.progress.send(crate::harness::LiveProgress {
            dependency_requests: vec![request],
            activity: Some("Verified dependency cache was retained for this task".into()),
            ..Default::default()
        })?;
        Ok(())
    }
}
