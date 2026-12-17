use super::*;
use crate::harness::{DependencyNeed, DependencyRequest, DependencyRequestStatus};

impl DependencyCacheSnapshotStore {
    pub(crate) fn lookup_automatic_cargo_restore(
        &self,
        task_id: &str,
        project_id: &str,
        need: &DependencyNeed,
    ) -> anyhow::Result<RestoreReceiptLookup> {
        if !receipt_scope(need) {
            return Ok(RestoreReceiptLookup::Missing);
        }
        let lock = self.lock_store()?;
        let Some(receipt) = self.read_receipt(task_id, project_id, need)? else {
            fs2::FileExt::unlock(&lock)?;
            return Ok(RestoreReceiptLookup::Missing);
        };
        let revision = receipt.revision;
        let result = match receipt.state {
            ReceiptState::Invalidated { denied } => {
                if denied {
                    RestoreReceiptLookup::Denied
                } else {
                    RestoreReceiptLookup::Invalidated
                }
            }
            ReceiptState::AutomaticPrepared(prepared) => {
                let PreparedReceiptData {
                    request_id,
                    decision,
                    cache_ref,
                    package_count,
                    cache_hits,
                    packages_downloaded,
                    bytes_downloaded,
                } = *prepared;
                anyhow::ensure!(
                    decision == DependencyDecision::AutoAuthorize
                        && crate::execution::contract::validate_dependency_request_id(&request_id)
                            .is_ok()
                        && cache_ref.validate().is_ok()
                        && cache_ref.task_id == task_id
                        && cache_ref.project_id == project_id
                        && cache_ref.ecosystem
                            == crate::execution::contract::DependencyCacheEcosystemV1::Cargo
                        && cache_ref.resolved_integrity
                            == need.lockfile_identity.as_deref().unwrap_or_default(),
                    "automatic Cargo restore receipt failed its scope checks"
                );
                RestoreReceiptLookup::Prepared(Box::new(AutomaticCargoRestoreReceipt {
                    request_id,
                    cache_ref,
                    revision,
                    package_count,
                    cache_hits,
                    packages_downloaded,
                    bytes_downloaded,
                }))
            }
        };
        fs2::FileExt::unlock(&lock)?;
        Ok(result)
    }

    pub(crate) fn record_automatic_cargo_restore(
        &self,
        request: &DependencyRequest,
        project_id: &str,
        cache_ref: &crate::execution::contract::DependencyCacheRefV1,
        expected_revision: u64,
    ) -> anyhow::Result<Option<u64>> {
        anyhow::ensure!(
            request.task_id == cache_ref.task_id
                && request.status == DependencyRequestStatus::Prepared
                && request.decision == DependencyDecision::AutoAuthorize
                && receipt_scope(&request.need)
                && crate::harness::dependency_decision_allowed(
                    &request.need,
                    DependencyDecision::AutoAuthorize,
                )
                && cache_ref.validate().is_ok()
                && cache_ref.project_id == project_id
                && cache_ref.resolved_integrity
                    == request
                        .need
                        .lockfile_identity
                        .as_deref()
                        .unwrap_or_default(),
            "automatic Cargo restore receipt does not match a prepared approved request"
        );
        self.check_retained(&request.id, cache_ref)?;
        let preparation = request.preparation.as_ref().ok_or_else(|| {
            anyhow::anyhow!("prepared automatic Cargo restore has no broker accounting")
        })?;
        anyhow::ensure!(
            matches!(
                preparation.status,
                Some(
                    crate::harness::DependencyPreparationStatus::Prepared
                        | crate::harness::DependencyPreparationStatus::AlreadyAvailable
                )
            ) && preparation.cache_refs.contains(cache_ref),
            "automatic Cargo restore is missing its recorded prepared cache reference"
        );
        let state = ReceiptState::AutomaticPrepared(Box::new(PreparedReceiptData {
            request_id: request.id.clone(),
            decision: DependencyDecision::AutoAuthorize,
            cache_ref: cache_ref.clone(),
            package_count: preparation.package_count,
            cache_hits: preparation.cache_hits,
            packages_downloaded: preparation.packages_downloaded,
            bytes_downloaded: preparation.bytes_downloaded,
        }));
        self.write_receipt(
            &request.task_id,
            project_id,
            &request.need,
            state,
            Some(expected_revision),
        )
    }

    pub(crate) fn receipt_revision(
        &self,
        task_id: &str,
        project_id: &str,
        need: &DependencyNeed,
    ) -> anyhow::Result<u64> {
        let lock = self.lock_store()?;
        let result = self.read_receipt(task_id, project_id, need);
        let unlock_result = fs2::FileExt::unlock(&lock);
        let revision = result?.map_or(0, |receipt| receipt.revision);
        unlock_result?;
        Ok(revision)
    }

    pub(crate) fn validate_receipt_revision(
        &self,
        task_id: &str,
        project_id: &str,
        need: &DependencyNeed,
        expected_revision: u64,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.receipt_revision(task_id, project_id, need)? == expected_revision,
            "dependency restore decision changed while cache transfer was in progress"
        );
        Ok(())
    }

    pub(crate) fn advance_transfer_revision(
        &self,
        task_id: &str,
        project_id: &str,
        need: &DependencyNeed,
        expected_revision: u64,
    ) -> anyhow::Result<Option<u64>> {
        self.write_receipt(
            task_id,
            project_id,
            need,
            ReceiptState::Invalidated { denied: false },
            Some(expected_revision),
        )
    }

    pub(crate) fn validate_prepared_receipt(
        &self,
        task_id: &str,
        project_id: &str,
        need: &DependencyNeed,
        expected: &AutomaticCargoRestoreReceipt,
    ) -> anyhow::Result<()> {
        let lookup = self.lookup_automatic_cargo_restore(task_id, project_id, need)?;
        anyhow::ensure!(
            matches!(lookup, RestoreReceiptLookup::Prepared(current)
                if current.revision == expected.revision
                    && current.request_id == expected.request_id
                    && current.cache_ref == expected.cache_ref),
            "automatic Cargo restore receipt changed before cache use"
        );
        Ok(())
    }

    pub(crate) fn invalidate_cargo_restore(
        &self,
        task_id: &str,
        project_id: &str,
        need: &DependencyNeed,
        denied: bool,
    ) -> anyhow::Result<()> {
        if denied && receipt_scope(need) {
            anyhow::ensure!(
                self.write_receipt(
                    task_id,
                    project_id,
                    need,
                    ReceiptState::Invalidated { denied: true },
                    None,
                )?
                .is_some(),
                "dependency denial was not recorded"
            );
        }
        Ok(())
    }
}
