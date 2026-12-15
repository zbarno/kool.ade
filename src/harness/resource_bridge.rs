//! Mediated, read-only resource retrieval for implementation workers.
// Its Unix broker is disabled on Windows; shared types remain for cross-platform UI and contracts.
#![cfg_attr(windows, allow(dead_code))]
use serde::{Deserialize, Serialize};
use std::path::Path;
#[cfg(unix)]
use std::{
    io::{self, Write},
    os::unix::net::UnixStream,
};

// The Docker-backed broker registry is Unix-only. Keep shared adapter contracts
// and dependency lockfile readers available on every platform while excluding
// Unix-only cache writers and Go/Pip runtime adapters from Windows builds.
mod adapter;
#[cfg(unix)]
mod broker;
#[cfg(windows)]
#[path = "resource_bridge/broker_windows.rs"]
mod broker;
mod budget;
mod cache_snapshot;
mod cargo;
mod debian_repository;
pub(crate) use debian_repository::{InstalledPackage, RepositoryPackagePlan};
pub(crate) use dependency::{cargo_lockfile_identity, cargo_lockfile_identity_from_contents};
mod attention;
pub(super) mod dependency;
pub(crate) mod fetch;
mod go;
mod npm;
mod pip;
mod policy;
mod proxy;
pub(crate) use attention::resource_attention;
mod secure_file;
#[cfg(all(test, unix))]
mod tests;

const MAX_REQUEST_BYTES: usize = 16 * 1024;
const MAX_REQUESTS: usize = 100;
const MAX_IN_FLIGHT_REQUESTS: usize = 16;
const MAX_SESSION_BYTES: usize = 512 * 1024 * 1024;
pub(crate) const SANDBOX_RESOURCE_DIR: &str = "/tmp/koolade-resource-files";

#[cfg(test)]
pub(crate) struct NpmFixtureArchive {
    pub(crate) archive: std::path::PathBuf,
    pub(crate) archive_url: String,
    pub(crate) registry_url: String,
}

#[cfg(all(test, unix))]
pub(crate) fn test_go_preparation_operations(
    fetch: impl Fn(&Path, &Path, usize) -> (usize, anyhow::Result<()>) + Send + Sync + 'static,
) -> std::sync::Arc<go::SharedPreparationOperations> {
    go::test_preparation_operations(fetch)
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ResourceRequest {
    #[serde(default)]
    action: ResourceAction,
    #[serde(default)]
    manager: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    dependency: Option<crate::harness::DependencyNeed>,
    #[serde(default)]
    dependency_request_id: Option<String>,
    #[serde(default)]
    retry_succeeded: Option<bool>,
    purpose: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CacheSnapshotResponse {
    pub status: String,
    pub cache_ref: crate::execution::contract::DependencyCacheRefV1,
    pub manifest: cache_snapshot::CacheSnapshotManifest,
    pub archive_bytes: usize,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CacheSnapshotRequest {
    pub action: String,
    pub dependency_request_id: String,
    pub ecosystem: crate::execution::contract::DependencyCacheEcosystemV1,
    pub project_id: String,
    pub target_arch: String,
    pub target_id: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub(crate) enum BrokerWireRequest {
    CacheSnapshot(CacheSnapshotRequest),
    Resource(ResourceRequest),
}

#[derive(Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ResourceAction {
    #[default]
    Fetch,
    PrepareNpm,
    PrepareNugetAudit,
    UnsupportedManager,
    DependencyRequest,
    DependencyRetryResult,
}

#[derive(Debug, Deserialize, Serialize)]
struct ResourceResponse {
    status: String,
    summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dependency_request: Option<crate::harness::DependencyRequest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dependency_result: Option<crate::harness::DependencyPreparationTelemetry>,
    #[serde(skip)]
    preparation: Option<crate::harness::DependencyPreparationTelemetry>,
    #[serde(skip)]
    bytes: usize,
}

pub(crate) use broker::ResourceBridge;
pub(crate) use cache_snapshot::CacheSnapshot;
pub(crate) use cache_snapshot::CacheSnapshotManifest;
pub(crate) use cache_snapshot::MAX_CACHE_SNAPSHOT_BYTES;
pub(crate) use dependency::system_install_packages;

impl ResourceResponse {
    fn needs_attention(summary: String) -> Self {
        Self::needs_attention_with_bytes(summary, 0)
    }

    fn needs_attention_with_bytes(summary: String, bytes: usize) -> Self {
        Self {
            status: "needs_attention".into(),
            summary,
            content: None,
            path: None,
            dependency_request: None,
            dependency_result: None,
            preparation: None,
            bytes,
        }
    }

    fn allowed_text(summary: String, content: String) -> Self {
        let bytes = content.len();
        Self {
            status: "allowed".into(),
            summary,
            content: Some(content),
            path: None,
            dependency_request: None,
            dependency_result: None,
            preparation: None,
            bytes,
        }
    }

    fn allowed_file(summary: String, path: String, bytes: usize) -> Self {
        Self {
            status: "allowed".into(),
            summary,
            content: None,
            path: Some(path),
            dependency_request: None,
            dependency_result: None,
            preparation: None,
            bytes,
        }
    }

    fn prepared(summary: String) -> Self {
        Self {
            status: "prepared".into(),
            summary,
            content: None,
            path: None,
            dependency_request: None,
            dependency_result: None,
            preparation: None,
            bytes: 0,
        }
    }

    fn dependency_outcome(status: &str, mut request: crate::harness::DependencyRequest) -> Self {
        let summary = request.summary();
        if request.preparation.is_none() {
            request.preparation = Some(crate::harness::DependencyPreparationTelemetry {
                status: Some(match status {
                    "prepared" => crate::harness::DependencyPreparationStatus::Prepared,
                    "already_available" => {
                        crate::harness::DependencyPreparationStatus::AlreadyAvailable
                    }
                    "authorization_required" => {
                        crate::harness::DependencyPreparationStatus::AuthorizationRequired
                    }
                    "denied" => crate::harness::DependencyPreparationStatus::Denied,
                    "unsupported" => crate::harness::DependencyPreparationStatus::Unsupported,
                    "integrity_failure" => {
                        crate::harness::DependencyPreparationStatus::IntegrityFailure
                    }
                    "source_rejected" => {
                        crate::harness::DependencyPreparationStatus::SourceRejected
                    }
                    "credentials_required" => {
                        crate::harness::DependencyPreparationStatus::CredentialsRequired
                    }
                    _ => crate::harness::DependencyPreparationStatus::Error,
                }),
                ..Default::default()
            });
        }
        let dependency_result = request.preparation.clone();
        Self {
            status: status.into(),
            summary,
            content: None,
            path: None,
            dependency_request: Some(request),
            dependency_result,
            preparation: None,
            bytes: 0,
        }
    }

    fn with_preparation(
        mut self,
        preparation: crate::harness::DependencyPreparationTelemetry,
    ) -> Self {
        self.preparation = Some(preparation);
        self
    }
}

#[cfg(unix)]
fn write_json(stream: &mut UnixStream, response: &ResourceResponse) -> io::Result<()> {
    serde_json::to_writer(&mut *stream, response).map_err(io::Error::other)?;
    stream.write_all(b"\n")
}

#[cfg(unix)]
fn set_private_dir(path: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

#[cfg(unix)]
fn set_private_file(path: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(windows)]
fn set_private_dir(path: &Path) -> anyhow::Result<()> {
    crate::persistence::setup_tasks::verify_private_acl(path)
}

#[cfg(windows)]
fn set_private_file(path: &Path) -> anyhow::Result<()> {
    crate::persistence::setup_tasks::verify_private_acl(path)
}
