mod binding;
pub(in crate::harness::resource_bridge::broker) use binding::bind_generated_cache_reference;

use super::{ResourceBridge, verified_preparation_status};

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
            .ok_or_else(|| anyhow::anyhow!("dependency cache has no matching broker request"))?
            .clone();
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
        let retained_refs = request
            .preparation
            .as_ref()
            .map(|preparation| preparation.cache_refs.as_slice())
            .unwrap_or_default();
        let has_retained_refs = !retained_refs.is_empty();
        if is_supported_cargo_restore(&request.need) {
            if retained_refs.is_empty() {
                anyhow::ensure!(
                    self.issued_cache_refs
                        .lock()
                        .map_err(|_| anyhow::anyhow!(
                            "issued cache reference state is unavailable"
                        ))?
                        .get(dependency_request_id)
                        == Some(cache_ref),
                    "fresh Cargo cache reference was not issued for this broker request"
                );
            } else {
                anyhow::ensure!(
                    retained_refs.contains(cache_ref),
                    "retained Cargo cache reference changed; fresh preparation is required"
                );
            }
        } else if !retained_refs.is_empty() {
            anyhow::ensure!(
                retained_refs.contains(cache_ref),
                "dependency cache reference differs from retained preparation"
            );
        }
        drop(requests);
        if is_supported_cargo_restore(&request.need) {
            let session = self
                .execution_session
                .lock()
                .map_err(|_| anyhow::anyhow!("execution session binding is unavailable"))?
                .clone()
                .ok_or_else(|| anyhow::anyhow!("Cargo restore has no bound execution session"))?;
            anyhow::ensure!(
                session.verify_authorization().is_ok()
                    && session.workspace().project_id == project_id
                    && session.target_id() == target_id
                    && session.cache_target_arch().as_deref() == Some(target_arch),
                "Cargo cache transfer is outside the current execution authorization"
            );
            let store = crate::execution::DependencyCacheSnapshotStore::new(
                crate::persistence::state_root().join("runtime-qa-dependency-caches"),
            );
            let expected_revision = self
                .restore_receipt_revisions
                .lock()
                .map_err(|_| anyhow::anyhow!("dependency receipt revision state is unavailable"))?
                .get(dependency_request_id)
                .copied()
                .ok_or_else(|| {
                    anyhow::anyhow!("dependency restore decision is no longer current")
                })?;
            store.validate_receipt_revision(
                task_id,
                project_id,
                &request.need,
                expected_revision,
            )?;
            if request.decision == crate::harness::DependencyDecision::AutoAuthorize {
                let lookup =
                    store.lookup_automatic_cargo_restore(task_id, project_id, &request.need)?;
                if has_retained_refs {
                    let crate::execution::RestoreReceiptLookup::Prepared(receipt) = lookup else {
                        anyhow::bail!("retained automatic Cargo cache receipt is unavailable");
                    };
                    anyhow::ensure!(
                        receipt.revision == expected_revision
                            && receipt.request_id == dependency_request_id
                            && receipt.cache_ref == *cache_ref,
                        "retained automatic Cargo cache reference changed before staging"
                    );
                    store.get(dependency_request_id, cache_ref)?;
                } else if let crate::execution::RestoreReceiptLookup::Prepared(receipt) = lookup
                    && receipt.request_id == dependency_request_id
                {
                    anyhow::ensure!(
                        receipt.revision == expected_revision && receipt.cache_ref == *cache_ref,
                        "automatic Cargo cache reference changed before staging"
                    );
                    store.get(dependency_request_id, cache_ref)?;
                }
            }
        }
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
    ) -> anyhow::Result<crate::harness::resource_bridge::cache_snapshot::CacheSnapshot> {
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
        let snapshot = crate::harness::resource_bridge::cache_snapshot::CacheSnapshot::capture(
            &root,
            task_id,
            ecosystem,
            project_id,
            resolved_integrity,
            target_arch,
            target_id,
        )?;
        if ecosystem == crate::execution::contract::DependencyCacheEcosystemV1::Cargo {
            let request_id = {
                let requests = self
                    .pending_dependency
                    .lock()
                    .map_err(|_| anyhow::anyhow!("dependency request state is unavailable"))?;
                let mut matches = requests.iter().filter(|request| {
                    request.task_id == task_id
                        && request.status == crate::harness::DependencyRequestStatus::Prepared
                        && is_supported_cargo_restore(&request.need)
                        && request.need.lockfile_identity.as_deref() == Some(resolved_integrity)
                });
                let request_id = matches.next().map(|request| request.id.clone());
                if request_id.is_some() {
                    anyhow::ensure!(
                        matches.next().is_none(),
                        "cache snapshot request is ambiguous"
                    );
                }
                request_id
            };
            if let Some(request_id) = request_id {
                bind_generated_cache_reference(
                    &self.pending_dependency,
                    &self.issued_cache_refs,
                    &request_id,
                    task_id,
                    &snapshot.cache_ref,
                )?;
            }
        }
        Ok(snapshot)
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
}

fn is_supported_cargo_restore(need: &crate::harness::DependencyNeed) -> bool {
    need.ecosystem == crate::harness::PackageEcosystem::Cargo
        && need.kind == crate::harness::DependencyKind::ExistingRestore
        && need.package.is_none()
        && need.version.is_none()
        && need.command == "cargo fetch --locked --offline"
        && need
            .lockfile_identity
            .as_deref()
            .is_some_and(|value| !value.is_empty())
        && need.introduced_packages.is_empty()
}
