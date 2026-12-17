use super::BrokerContext;
use crate::harness::{
    DependencyNeed, DependencyPreparationStatus as PreparationStatus, DependencyRequest,
    DependencyRequestStatus as RequestStatus, PackageEcosystem,
};

pub(super) fn capture_transfer_revision(
    context: &BrokerContext<'_>,
    request: &DependencyRequest,
) -> anyhow::Result<()> {
    if !is_supported_restore(&request.need) {
        return Ok(());
    }
    let (Some(task_id), Some(session)) = (context.task_id, context.execution_session.as_ref())
    else {
        return Ok(());
    };
    let revision = snapshot_store().receipt_revision(
        task_id,
        &session.workspace().project_id,
        &request.need,
    )?;
    context
        .restore_receipt_revisions
        .lock()
        .map_err(|_| anyhow::anyhow!("dependency receipt revision state is unavailable"))?
        .insert(request.id.clone(), revision);
    Ok(())
}

pub(super) fn reusable_preparation(
    context: &BrokerContext<'_>,
    candidate: &DependencyRequest,
) -> anyhow::Result<Option<DependencyRequest>> {
    let Some(task_id) = context.task_id else {
        return Ok(None);
    };
    if !is_supported_restore(&candidate.need) {
        return Ok(None);
    }
    let Some(session) = context.execution_session.as_ref() else {
        return Ok(None);
    };
    let Some(target_arch) = session.cache_target_arch() else {
        return Ok(None);
    };
    if session.verify_authorization().is_err()
        || session.workspace().task_id != task_id
        || !crate::harness::dependency_decision_allowed(
            &candidate.need,
            crate::harness::DependencyDecision::AutoAuthorize,
        )
    {
        return Ok(None);
    }
    let store = snapshot_store();
    let receipt = store.lookup_automatic_cargo_restore(
        task_id,
        &session.workspace().project_id,
        &candidate.need,
    )?;
    let crate::execution::RestoreReceiptLookup::Prepared(receipt) = receipt else {
        return Ok(None);
    };
    let reference = &receipt.cache_ref;
    if reference.task_id != task_id
        || reference.project_id != session.workspace().project_id
        || reference.target_id != session.target_id()
        || reference.target_arch != target_arch
        || reference.ecosystem != crate::execution::contract::DependencyCacheEcosystemV1::Cargo
        || reference.resolved_integrity
            != candidate
                .need
                .lockfile_identity
                .as_deref()
                .unwrap_or_default()
        || store
            .check_retained(&receipt.request_id, reference)
            .is_err()
    {
        return Ok(None);
    }
    store.validate_prepared_receipt(
        task_id,
        &session.workspace().project_id,
        &candidate.need,
        &receipt,
    )?;
    let mut reused = candidate.clone();
    reused.id = receipt.request_id;
    reused.task_id = task_id.to_owned();
    reused.decision = crate::harness::DependencyDecision::AutoAuthorize;
    reused.status = RequestStatus::Prepared;
    let preparation = crate::harness::DependencyPreparationTelemetry {
        status: Some(PreparationStatus::AlreadyAvailable),
        authorization_source: super::activity::authorization_source(reused.decision),
        package_count: receipt.package_count,
        cache_hits: receipt.cache_hits,
        packages_downloaded: receipt.packages_downloaded,
        bytes_downloaded: receipt.bytes_downloaded,
        cache_refs: vec![receipt.cache_ref],
        ..Default::default()
    };
    reused.preparation = Some(preparation);
    context
        .restore_receipt_revisions
        .lock()
        .map_err(|_| anyhow::anyhow!("dependency receipt revision state is unavailable"))?
        .insert(reused.id.clone(), receipt.revision);
    Ok(Some(reused))
}

pub(super) fn latest_restore_was_denied(
    context: &BrokerContext<'_>,
    need: &DependencyNeed,
) -> anyhow::Result<bool> {
    let (Some(task_id), Some(session)) = (context.task_id, context.execution_session.as_ref())
    else {
        return Ok(false);
    };
    Ok(matches!(
        snapshot_store().lookup_automatic_cargo_restore(
            task_id,
            &session.workspace().project_id,
            need,
        )?,
        crate::execution::RestoreReceiptLookup::Denied
    ))
}

pub(super) fn mark_reused(mut request: DependencyRequest) -> DependencyRequest {
    request.status = RequestStatus::Prepared;
    let authorization_source = super::activity::authorization_source(request.decision);
    let preparation = request.preparation.get_or_insert_with(Default::default);
    preparation.status = Some(PreparationStatus::AlreadyAvailable);
    preparation.authorization_source = authorization_source;
    const REUSE_NOTE: &str = "Kool.ad/e revalidated and reused this prepared offline locked restore; no authorization or package preparation was repeated.";
    if !request.rationale.contains(REUSE_NOTE) {
        request.rationale = format!("{} {REUSE_NOTE}", request.rationale);
    }
    request
}

fn is_supported_restore(need: &DependencyNeed) -> bool {
    need.ecosystem == PackageEcosystem::Cargo
        && need.kind == crate::harness::DependencyKind::ExistingRestore
        && need
            .lockfile_identity
            .as_deref()
            .is_some_and(|identity| !identity.is_empty())
        && need.command == "cargo fetch --locked --offline"
        && need.introduced_packages.is_empty()
}

fn snapshot_store() -> crate::execution::DependencyCacheSnapshotStore {
    crate::execution::DependencyCacheSnapshotStore::new(
        crate::persistence::state_root().join("runtime-qa-dependency-caches"),
    )
}

#[cfg(test)]
#[path = "reuse/tests.rs"]
mod tests;
