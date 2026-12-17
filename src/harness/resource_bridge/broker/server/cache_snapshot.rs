use super::BrokerContext;
use crate::harness::resource_bridge::CacheSnapshotRequest;

pub(super) fn prepare_cache_snapshot(
    context: &BrokerContext<'_>,
    request: &CacheSnapshotRequest,
) -> anyhow::Result<crate::harness::resource_bridge::cache_snapshot::CacheSnapshot> {
    anyhow::ensure!(
        request.action == "cache_snapshot",
        "cache snapshot action is invalid"
    );
    let task_id = context
        .task_id
        .ok_or_else(|| anyhow::anyhow!("cache broker is not bound to a task"))?;
    let approved = {
        let requests = context
            .dependency
            .lock()
            .map_err(|_| anyhow::anyhow!("dependency authorization state is unavailable"))?;
        prepared_dependency(&requests, &request.dependency_request_id, task_id)?.clone()
    };
    anyhow::ensure!(
        approved.id == request.dependency_request_id
            && approved.task_id == task_id
            && approved.status == crate::harness::DependencyRequestStatus::Prepared,
        "cache snapshot does not match the prepared dependency authorization"
    );
    let ecosystem = match approved.need.ecosystem {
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
        ecosystem == request.ecosystem,
        "cache ecosystem differs from authorization"
    );
    let reusable_cargo_scope = ecosystem
        == crate::execution::contract::DependencyCacheEcosystemV1::Cargo
        && approved.need.kind == crate::harness::DependencyKind::ExistingRestore
        && approved.need.package.is_none()
        && approved.need.version.is_none()
        && approved.need.command == "cargo fetch --locked --offline"
        && approved.need.introduced_packages.is_empty()
        && approved.need.lockfile_identity.is_some();
    let preparation = approved.preparation.as_ref();
    if reusable_cargo_scope
        && preparation.is_some_and(|preparation| !preparation.cache_refs.is_empty())
    {
        let preparation = preparation.expect("checked above");
        anyhow::ensure!(
            preparation.cache_refs.len() == 1,
            "retained Cargo cache reference is ambiguous; a fresh dependency preparation is required"
        );
        let session = context.execution_session.as_ref().ok_or_else(|| {
            anyhow::anyhow!("retained Cargo restore has no bound execution session")
        })?;
        anyhow::ensure!(
            session.verify_authorization().is_ok()
                && session.workspace().task_id == task_id
                && session.workspace().project_id == request.project_id
                && session.target_id() == request.target_id
                && session.cache_target_arch().as_deref() == Some(request.target_arch.as_str()),
            "retained Cargo restore is outside the freshly authorized execution binding"
        );
        let cache_ref = &preparation.cache_refs[0];
        anyhow::ensure!(
            crate::harness::dependency_decision_allowed(&approved.need, approved.decision),
            "cache snapshot authorization no longer satisfies current dependency policy"
        );
        anyhow::ensure!(
            cache_ref.validate().is_ok()
                && cache_ref.task_id == task_id
                && cache_ref.project_id == request.project_id
                && cache_ref.target_id == request.target_id
                && cache_ref.target_arch == request.target_arch
                && cache_ref.ecosystem == ecosystem
                && cache_ref.resolved_integrity
                    == approved
                        .need
                        .lockfile_identity
                        .as_deref()
                        .unwrap_or_default(),
            "retained Cargo cache reference does not match the approved binding; fresh preparation is required"
        );
        let store = cache_snapshot_store();
        let revision = request_receipt_revision(context, &approved.id)?;
        store.validate_receipt_revision(task_id, &request.project_id, &approved.need, revision)?;
        if reusable_cargo_scope
            && approved.decision == crate::harness::DependencyDecision::AutoAuthorize
        {
            let crate::execution::RestoreReceiptLookup::Prepared(receipt) = store
                .lookup_automatic_cargo_restore(task_id, &request.project_id, &approved.need)?
            else {
                anyhow::bail!("automatic Cargo restore receipt was denied or invalidated")
            };
            anyhow::ensure!(
                receipt.revision == revision
                    && receipt.request_id == approved.id
                    && receipt.cache_ref == *cache_ref,
                "automatic Cargo restore receipt changed; a fresh dependency preparation is required"
            );
        }
        return store.get(&approved.id, cache_ref);
    }
    if reusable_cargo_scope {
        let revision = request_receipt_revision(context, &approved.id)?;
        let store = cache_snapshot_store();
        store.validate_receipt_revision(task_id, &request.project_id, &approved.need, revision)?;
        if approved.decision == crate::harness::DependencyDecision::AutoAuthorize
            && matches!(
                store.lookup_automatic_cargo_restore(
                    task_id,
                    &request.project_id,
                    &approved.need,
                )?,
                crate::execution::RestoreReceiptLookup::Prepared(receipt)
                    if receipt.request_id == approved.id && receipt.revision == revision
            )
        {
            anyhow::bail!(
                "automatic Cargo restore lost its retained cache reference; a fresh preparation is required"
            );
        }
        let session = context.execution_session.as_ref().ok_or_else(|| {
            anyhow::anyhow!("locked Cargo restore has no bound execution session")
        })?;
        anyhow::ensure!(
            session.verify_authorization().is_ok()
                && session.workspace().task_id == task_id
                && session.workspace().project_id == request.project_id
                && session.target_id() == request.target_id
                && session.cache_target_arch().as_deref() == Some(request.target_arch.as_str()),
            "locked Cargo restore is outside the freshly authorized execution binding"
        );
        anyhow::ensure!(
            crate::harness::dependency_decision_allowed(&approved.need, approved.decision),
            "locked Cargo restore no longer satisfies current approval policy"
        );
        let snapshot = crate::harness::resource_bridge::cache_snapshot::CacheSnapshot::capture(
            context.cargo_cache,
            task_id,
            ecosystem,
            &request.project_id,
            approved
                .need
                .lockfile_identity
                .as_deref()
                .unwrap_or_default(),
            &request.target_arch,
            &request.target_id,
        )?;
        snapshot
            .manifest
            .validate_ref(&snapshot.cache_ref, &snapshot.archive)?;
        store.validate_receipt_revision(task_id, &request.project_id, &approved.need, revision)?;
        super::super::lifecycle::cache_reference::bind_generated_cache_reference(
            context.dependency,
            context.issued_cache_refs,
            &approved.id,
            task_id,
            &snapshot.cache_ref,
        )?;
        return Ok(snapshot);
    }
    let resolved_integrity = approved.need.lockfile_identity.clone().unwrap_or_else(|| {
        use sha2::{Digest, Sha256};
        format!(
            "sha256:{:x}",
            Sha256::digest(serde_json::to_vec(&approved.need).unwrap_or_default())
        )
    });
    let root = match ecosystem {
        crate::execution::contract::DependencyCacheEcosystemV1::Npm => {
            context.npm_cache.to_path_buf()
        }
        crate::execution::contract::DependencyCacheEcosystemV1::Cargo => {
            context.cargo_cache.to_path_buf()
        }
        crate::execution::contract::DependencyCacheEcosystemV1::Pip => {
            crate::harness::resource_bridge::pip::snapshot_root(
                context.pip_cache,
                &resolved_integrity,
            )?
        }
        crate::execution::contract::DependencyCacheEcosystemV1::Go => {
            crate::harness::resource_bridge::go::snapshot_root(
                context.go_cache,
                &resolved_integrity,
            )?
        }
    };
    let snapshot = crate::harness::resource_bridge::cache_snapshot::CacheSnapshot::capture(
        &root,
        task_id,
        ecosystem,
        &request.project_id,
        &resolved_integrity,
        &request.target_arch,
        &request.target_id,
    )?;
    snapshot
        .manifest
        .validate_ref(&snapshot.cache_ref, &snapshot.archive)?;
    Ok(snapshot)
}

fn cache_snapshot_store() -> crate::execution::DependencyCacheSnapshotStore {
    crate::execution::DependencyCacheSnapshotStore::new(
        crate::persistence::state_root().join("runtime-qa-dependency-caches"),
    )
}

fn request_receipt_revision(context: &BrokerContext<'_>, request_id: &str) -> anyhow::Result<u64> {
    context
        .restore_receipt_revisions
        .lock()
        .map_err(|_| anyhow::anyhow!("dependency receipt revision state is unavailable"))?
        .get(request_id)
        .copied()
        .ok_or_else(|| anyhow::anyhow!("dependency restore decision is no longer current"))
}

pub(super) fn prepared_dependency<'a>(
    requests: &'a [crate::harness::DependencyRequest],
    dependency_request_id: &str,
    task_id: &str,
) -> anyhow::Result<&'a crate::harness::DependencyRequest> {
    let request = requests
        .iter()
        .find(|request| request.id == dependency_request_id)
        .ok_or_else(|| {
            anyhow::anyhow!("no matching dependency request is available for cache transfer")
        })?;
    anyhow::ensure!(
        request.task_id == task_id
            && request.status == crate::harness::DependencyRequestStatus::Prepared,
        "cache snapshot does not match the prepared dependency authorization"
    );
    Ok(request)
}
