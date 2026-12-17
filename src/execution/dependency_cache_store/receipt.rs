use super::*;
use crate::harness::{DependencyDecision, DependencyKind, DependencyNeed, PackageEcosystem};
use serde::{Deserialize, Serialize};

const MAX_RECEIPTS: usize = 512;
const MAX_RECEIPT_BYTES: usize = 128 * 1024;

#[cfg(test)]
mod tests;

mod operations;
pub(super) mod storage;

#[derive(Clone, Debug)]
pub(crate) struct AutomaticCargoRestoreReceipt {
    pub request_id: String,
    pub cache_ref: crate::execution::contract::DependencyCacheRefV1,
    pub revision: u64,
    pub package_count: u64,
    pub cache_hits: u64,
    pub packages_downloaded: u64,
    pub bytes_downloaded: u64,
}

pub(crate) enum RestoreReceiptLookup {
    Missing,
    Invalidated,
    Denied,
    Prepared(Box<AutomaticCargoRestoreReceipt>),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct RestoreScope {
    ecosystem: PackageEcosystem,
    package: Option<String>,
    version: Option<String>,
    source: Option<String>,
    command: String,
    kind: DependencyKind,
    lockfile_identity: Option<String>,
    introduced_packages: Vec<crate::harness::DependencyPackageIdentity>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ReceiptFile {
    schema_version: u16,
    #[serde(default)]
    revision: u64,
    task_id: String,
    project_id: String,
    scope: RestoreScope,
    state: ReceiptState,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case", tag = "state", deny_unknown_fields)]
enum ReceiptState {
    Invalidated { denied: bool },
    AutomaticPrepared(Box<PreparedReceiptData>),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PreparedReceiptData {
    request_id: String,
    decision: DependencyDecision,
    cache_ref: crate::execution::contract::DependencyCacheRefV1,
    package_count: u64,
    cache_hits: u64,
    packages_downloaded: u64,
    bytes_downloaded: u64,
}

impl From<&DependencyNeed> for RestoreScope {
    fn from(need: &DependencyNeed) -> Self {
        Self {
            ecosystem: need.ecosystem,
            package: need.package.clone(),
            version: need.version.clone(),
            source: need.source.clone(),
            command: need.command.clone(),
            kind: need.kind,
            lockfile_identity: need.lockfile_identity.clone(),
            introduced_packages: need.introduced_packages.clone(),
        }
    }
}

pub(super) fn receipt_scope(need: &DependencyNeed) -> bool {
    need.ecosystem == PackageEcosystem::Cargo
        && need.kind == DependencyKind::ExistingRestore
        && need.package.is_none()
        && need.version.is_none()
        && need.command == "cargo fetch --locked --offline"
        && need
            .lockfile_identity
            .as_deref()
            .is_some_and(|identity| !identity.is_empty())
        && need.introduced_packages.is_empty()
}

fn error_chain_not_found(error: &anyhow::Error) -> bool {
    error
        .chain()
        .filter_map(|cause| cause.downcast_ref::<std::io::Error>())
        .any(|error| error.kind() == std::io::ErrorKind::NotFound)
}
