use super::super::verified_preparation_status;

const MAX_ISSUED_CACHE_REFS: usize = 16;

pub(in crate::harness::resource_bridge::broker) fn bind_generated_cache_reference(
    pending: &std::sync::Mutex<Vec<crate::harness::DependencyRequest>>,
    issued: &std::sync::Mutex<
        std::collections::HashMap<String, crate::execution::contract::DependencyCacheRefV1>,
    >,
    request_id: &str,
    task_id: &str,
    cache_ref: &crate::execution::contract::DependencyCacheRefV1,
) -> anyhow::Result<()> {
    cache_ref.validate()?;
    let request = pending
        .lock()
        .map_err(|_| anyhow::anyhow!("dependency request state is unavailable"))?
        .iter()
        .find(|request| request.id == request_id)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("cache snapshot has no matching broker request"))?;
    anyhow::ensure!(
        request.task_id == task_id
            && request.status == crate::harness::DependencyRequestStatus::Prepared
            && request.need.ecosystem == crate::harness::PackageEcosystem::Cargo
            && request.need.kind == crate::harness::DependencyKind::ExistingRestore
            && request.need.package.is_none()
            && request.need.version.is_none()
            && request.need.command == "cargo fetch --locked --offline"
            && request.need.introduced_packages.is_empty()
            && request.need.lockfile_identity.as_deref()
                == Some(cache_ref.resolved_integrity.as_str())
            && cache_ref.task_id == task_id
            && cache_ref.ecosystem == crate::execution::contract::DependencyCacheEcosystemV1::Cargo
            && request.preparation.as_ref().is_some_and(|preparation| {
                verified_preparation_status(preparation.status, request.need.ecosystem)
            }),
        "generated Cargo cache reference does not match a prepared locked restore"
    );
    let mut issued = issued
        .lock()
        .map_err(|_| anyhow::anyhow!("issued cache reference state is unavailable"))?;
    if let Some(existing) = issued.get(request_id) {
        anyhow::ensure!(
            existing == cache_ref,
            "generated cache reference changed for this broker request"
        );
    } else {
        anyhow::ensure!(
            issued.len() < MAX_ISSUED_CACHE_REFS,
            "too many unstaged cache references are pending"
        );
        issued.insert(request_id.to_owned(), cache_ref.clone());
    }
    Ok(())
}
