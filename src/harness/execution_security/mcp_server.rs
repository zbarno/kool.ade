use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

mod check_handoff;
mod protocol;
#[cfg(unix)]
mod resource;
#[cfg(windows)]
#[path = "mcp_server/resource_windows.rs"]
mod resource;
mod tools;

pub(crate) use check_handoff::CheckHandoffGuard;
#[cfg(unix)]
pub(crate) use check_handoff::FailureEvidence;
pub(crate) use check_handoff::StageOutArchiveFailure;
#[cfg(unix)]
pub(crate) use check_handoff::{
    Handoff, activate_changed_source_retry_session, arm_changed_source_retry,
    changed_source_retry_session_is_active, check_before_focused_test_for_session,
    clear_changed_source_retry_for_session, deactivate_changed_source_retry_session,
    expire_changed_source_retry_for_session, focused_diagnostic_strategy_digest,
    reconcile_focused_test_passes_for_session, record_failed_focused_test_with_source,
    record_failed_focused_test_with_strategy_digest_for_session,
    record_stage_out_archive_outcome_for_session, record_successful_focused_check_for_session,
    record_successful_source_inspection_for_session,
};
#[cfg(test)]
pub(crate) use check_handoff::{
    check_before_focused_test, record_failed_focused_test_with_strategy_digest,
    record_stage_out_archive_outcome, record_successful_focused_check,
    record_successful_source_inspection,
};
#[cfg(test)]
pub(crate) use check_handoff::{reconcile_focused_test_passes, test_focused_failure_snapshot};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BoundaryAccess {
    ReadOnly,
    InvestigationBroker,
    Implementation,
    RuntimeQaScreenshotReview,
    ComputerUseOnly,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScreenshotAccessV1 {
    pub root: PathBuf,
    pub audit_root: PathBuf,
    pub sha256_by_id: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlannerReferenceAccessV1 {
    pub binding: crate::artifacts::reference_selection::PlannerReferenceBinding,
    pub sha256: String,
    pub total_bytes: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ComputerUseBridgeConfigV1 {
    pub socket_path: PathBuf,
    pub bridge_session_id: String,
    pub capability_id: String,
    pub task_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ServerConfigV2 {
    pub protocol_version: u16,
    pub access: BoundaryAccess,
    pub session_id: String,
    pub task_id: String,
    pub workspace_id: String,
    pub capability_id: String,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub target_arch: Option<String>,
    pub resource_socket: Option<PathBuf>,
    pub resource_cache: Option<PathBuf>,
    #[serde(default)]
    pub screenshot_access: Option<ScreenshotAccessV1>,
    #[serde(default)]
    pub investigation_authorization:
        Option<crate::core::investigation_broker::InvestigationAuthorizationV1>,
    #[serde(default)]
    pub computer_use: Option<ComputerUseBridgeConfigV1>,
    #[serde(default)]
    pub planner_reference: Option<PlannerReferenceAccessV1>,
    #[serde(default)]
    pub confirmed_app_owned_gates: Vec<crate::harness::AppOwnedFullSuiteGate>,
}

pub(crate) type ServerConfig = ServerConfigV2;

impl ServerConfigV2 {
    pub(crate) fn implementation(
        binding: &super::session_bridge::SessionBinding,
        bridge: &crate::harness::resource_bridge::ResourceBridge,
        confirmed_app_owned_gates: Vec<crate::harness::AppOwnedFullSuiteGate>,
    ) -> Self {
        Self {
            protocol_version: 2,
            access: BoundaryAccess::Implementation,
            session_id: binding.session_id.clone(),
            task_id: binding.task_id.clone(),
            workspace_id: binding.workspace_id.clone(),
            capability_id: binding.capability_id.clone(),
            target_id: Some(binding.target_id.clone()),
            target_arch: binding.target_arch.clone(),
            resource_socket: Some(bridge.socket_path().to_path_buf()),
            resource_cache: Some(bridge.cache_path().to_path_buf()),
            screenshot_access: None,
            investigation_authorization: None,
            computer_use: None,
            planner_reference: None,
            confirmed_app_owned_gates,
        }
    }

    pub(crate) fn investigation_broker(
        binding: &super::session_bridge::SessionBinding,
        authorization: crate::core::investigation_broker::InvestigationAuthorizationV1,
    ) -> Self {
        Self {
            protocol_version: 2,
            access: BoundaryAccess::InvestigationBroker,
            session_id: binding.session_id.clone(),
            task_id: binding.task_id.clone(),
            workspace_id: binding.workspace_id.clone(),
            capability_id: binding.capability_id.clone(),
            target_id: Some(binding.target_id.clone()),
            target_arch: binding.target_arch.clone(),
            resource_socket: None,
            resource_cache: None,
            screenshot_access: None,
            investigation_authorization: Some(authorization),
            computer_use: None,
            planner_reference: None,
            confirmed_app_owned_gates: Vec::new(),
        }
    }

    pub(crate) fn read_only(binding: &super::session_bridge::SessionBinding) -> Self {
        Self {
            protocol_version: 2,
            access: BoundaryAccess::ReadOnly,
            session_id: binding.session_id.clone(),
            task_id: binding.task_id.clone(),
            workspace_id: binding.workspace_id.clone(),
            capability_id: binding.capability_id.clone(),
            target_id: Some(binding.target_id.clone()),
            target_arch: binding.target_arch.clone(),
            resource_socket: None,
            resource_cache: None,
            screenshot_access: None,
            investigation_authorization: None,
            computer_use: None,
            planner_reference: None,
            confirmed_app_owned_gates: Vec::new(),
        }
    }

    pub(crate) fn runtime_qa_screenshot_review(
        session_id: String,
        task_id: String,
        workspace_id: String,
        capability_id: String,
        root: PathBuf,
        audit_root: PathBuf,
        sha256_by_id: std::collections::BTreeMap<String, String>,
    ) -> Self {
        Self {
            protocol_version: 2,
            access: BoundaryAccess::RuntimeQaScreenshotReview,
            session_id,
            task_id,
            workspace_id,
            capability_id,
            target_id: None,
            target_arch: None,
            resource_socket: None,
            resource_cache: None,
            screenshot_access: Some(ScreenshotAccessV1 {
                root,
                audit_root,
                sha256_by_id,
            }),
            investigation_authorization: None,
            computer_use: None,
            planner_reference: None,
            confirmed_app_owned_gates: Vec::new(),
        }
    }

    pub(crate) fn computer_use_only(task_id: String, binding: ComputerUseBridgeConfigV1) -> Self {
        Self {
            protocol_version: 2,
            access: BoundaryAccess::ComputerUseOnly,
            session_id: binding.bridge_session_id.clone(),
            task_id,
            workspace_id: String::new(),
            capability_id: binding.capability_id.clone(),
            target_id: None,
            target_arch: None,
            resource_socket: None,
            resource_cache: None,
            screenshot_access: None,
            investigation_authorization: None,
            computer_use: Some(binding),
            planner_reference: None,
            confirmed_app_owned_gates: Vec::new(),
        }
    }

    pub(crate) fn attach_computer_use(
        &mut self,
        binding: ComputerUseBridgeConfigV1,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.task_id == binding.task_id
                && self.session_id != binding.bridge_session_id
                && self.capability_id != binding.capability_id,
            "Computer Use authority does not match this MCP session"
        );
        self.computer_use = Some(binding);
        Ok(())
    }

    pub(crate) fn attach_planner_reference(
        &mut self,
        lease: &crate::artifacts::reference_selection::PlannerReferenceLease,
    ) {
        self.planner_reference = Some(PlannerReferenceAccessV1 {
            binding: lease.binding.clone(),
            sha256: lease.sha256.clone(),
            total_bytes: lease.total_bytes(),
        });
    }

    fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.protocol_version == 2,
            "Unsupported MCP execution protocol"
        );
        crate::execution::contract::validate_identifier(&self.session_id)?;
        crate::execution::contract::validate_identifier(&self.task_id)?;
        crate::execution::contract::validate_identifier(&self.capability_id)?;
        let project_id = if self.access == BoundaryAccess::ComputerUseOnly {
            anyhow::ensure!(
                self.workspace_id.is_empty(),
                "Computer Use-only MCP cannot bind a repository workspace"
            );
            ""
        } else {
            let mut workspace_parts = self.workspace_id.split(':');
            let project_id = workspace_parts.next().unwrap_or_default();
            let task_id = workspace_parts.next().unwrap_or_default();
            let source_sha = workspace_parts.next().unwrap_or_default();
            anyhow::ensure!(
                workspace_parts.next().is_none()
                    && crate::execution::contract::validate_identifier(project_id).is_ok()
                    && crate::execution::contract::validate_identifier(task_id).is_ok()
                    && task_id == self.task_id
                    && crate::execution::contract::is_valid_sha(source_sha),
                "MCP workspace identity is invalid"
            );
            project_id
        };
        if let Some(computer_use) = &self.computer_use {
            crate::execution::contract::validate_identifier(&computer_use.bridge_session_id)?;
            crate::execution::contract::validate_identifier(&computer_use.capability_id)?;
            crate::execution::contract::validate_identifier(&computer_use.task_id)?;
            anyhow::ensure!(
                computer_use.task_id == self.task_id
                    && computer_use.capability_id != self.capability_id
                    && !computer_use.socket_path.as_os_str().is_empty(),
                "Computer Use MCP binding is invalid"
            );
        } else {
            anyhow::ensure!(
                self.access != BoundaryAccess::ComputerUseOnly,
                "Computer Use-only MCP requires its app-owned broker"
            );
        }
        if let Some(reference) = &self.planner_reference {
            anyhow::ensure!(
                matches!(
                    self.access,
                    BoundaryAccess::ReadOnly | BoundaryAccess::Implementation
                ) && reference.total_bytes
                    <= crate::artifacts::reference_selection::MAX_IMPORTED_REFERENCE_BYTES
                    && reference.sha256.len() == 64
                    && reference
                        .sha256
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit()),
                "Planner reference MCP binding is invalid"
            );
        }
        match self.access {
            BoundaryAccess::ReadOnly => {
                anyhow::ensure!(
                    self.resource_socket.is_none()
                        && self.resource_cache.is_none()
                        && self.screenshot_access.is_none()
                        && self.investigation_authorization.is_none(),
                    "Read-only MCP tools cannot access resource brokers"
                );
            }
            BoundaryAccess::InvestigationBroker => {
                anyhow::ensure!(
                    self.resource_socket.is_none()
                        && self.resource_cache.is_none()
                        && self.screenshot_access.is_none(),
                    "Manager investigation cannot access execution or resource brokers"
                );
                let authorization = self
                    .investigation_authorization
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("Manager investigation authority is missing"))?;
                anyhow::ensure!(
                    authorization.task_id == self.task_id
                        && authorization.project_id == project_id
                        && authorization.workspace_id
                            == format!(
                                "{}:{}:{}",
                                authorization.project_id, self.task_id, authorization.source_sha
                            )
                        && authorization.profile.key.repository_id == authorization.repository_id
                        && authorization.profile.key.source_ref == authorization.source_ref
                        && authorization.profile.key.commit_sha == authorization.source_sha,
                    "Manager investigation authority does not match its MCP session"
                );
                authorization
                    .profile
                    .validate()
                    .map_err(|_| anyhow::anyhow!("Manager investigation profile is invalid"))?;
                let receipt_root = std::fs::symlink_metadata(&authorization.receipt_root)?;
                anyhow::ensure!(
                    receipt_root.is_dir() && !receipt_root.file_type().is_symlink(),
                    "Manager investigation receipt handoff is not a directory"
                );
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    anyhow::ensure!(
                        receipt_root.permissions().mode() & 0o077 == 0,
                        "Manager investigation receipt handoff is not private"
                    );
                }
            }
            BoundaryAccess::Implementation => {
                anyhow::ensure!(
                    self.screenshot_access.is_none() && self.investigation_authorization.is_none(),
                    "implementation MCP tools cannot access runtime QA screenshots"
                );
                anyhow::ensure!(
                    self.resource_socket.is_some() && self.resource_cache.is_some(),
                    "Implementation MCP tools require the application resource broker"
                );
                anyhow::ensure!(
                    self.target_id.is_some() && self.target_arch.is_some(),
                    "Implementation MCP cache target is unavailable"
                );
            }
            BoundaryAccess::RuntimeQaScreenshotReview => {
                anyhow::ensure!(
                    self.resource_socket.is_none()
                        && self.resource_cache.is_none()
                        && self.target_id.is_none()
                        && self.target_arch.is_none()
                        && self.investigation_authorization.is_none(),
                    "runtime QA screenshot review cannot access repository or resource tools"
                );
                let access = self.screenshot_access.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("runtime QA screenshot review has no approved image set")
                })?;
                anyhow::ensure!(
                    access.sha256_by_id.len() <= 2_048
                        && access.sha256_by_id.iter().all(|(id, hash)| {
                            uuid::Uuid::parse_str(id)
                                .is_ok_and(|parsed| parsed.hyphenated().to_string() == *id)
                                && hash.len() == 64
                                && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
                        }),
                    "runtime QA screenshot review image allowlist is invalid"
                );
            }
            BoundaryAccess::ComputerUseOnly => {
                anyhow::ensure!(
                    self.resource_socket.is_none()
                        && self.resource_cache.is_none()
                        && self.target_id.is_none()
                        && self.target_arch.is_none()
                        && self.screenshot_access.is_none()
                        && self.investigation_authorization.is_none(),
                    "Computer Use-only MCP cannot access repository or resource tools"
                );
            }
        }
        Ok(())
    }
}

pub(crate) fn serve(config_path: &Path) -> anyhow::Result<()> {
    let metadata = std::fs::metadata(config_path)?;
    anyhow::ensure!(
        metadata.is_file() && metadata.len() <= 1024 * 1024,
        "MCP server configuration is invalid"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        anyhow::ensure!(
            metadata.uid() == unsafe { geteuid() } && metadata.permissions().mode() & 0o077 == 0,
            "MCP server configuration must be private to the current user"
        );
    }
    #[cfg(windows)]
    crate::persistence::setup_tasks::verify_private_acl(config_path)?;
    let config: ServerConfig = serde_json::from_slice(&std::fs::read(config_path)?)?;
    config.validate()?;
    if let Some(access) = &config.screenshot_access {
        let parent = config_path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("MCP config path has no private parent"))?;
        anyhow::ensure!(
            access.root == parent.join("qa-screenshots")
                && access.audit_root == parent.join("qa-screenshot-views"),
            "runtime QA screenshot paths must stay under the private MCP session"
        );
    }
    if let Some(computer_use) = &config.computer_use {
        let parent = config_path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("MCP config path has no private parent"))?;
        anyhow::ensure!(
            computer_use.socket_path == parent.join("computer-use.sock"),
            "Computer Use broker path must stay under the private MCP session"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
            let socket = std::fs::symlink_metadata(&computer_use.socket_path)?;
            anyhow::ensure!(
                socket.file_type().is_socket()
                    && socket.uid() == unsafe { geteuid() }
                    && socket.permissions().mode() & 0o077 == 0,
                "Computer Use broker socket must be a private socket owned by the current user"
            );
        }
    }
    protocol::serve(config_path, &config)
}

#[cfg(unix)]
unsafe extern "C" {
    fn geteuid() -> u32;
}
