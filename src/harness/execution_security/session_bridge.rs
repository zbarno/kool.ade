use crate::execution::session::ExecutionSession;
use serde::{Deserialize, Serialize};
use std::{
    os::unix::{fs::PermissionsExt, net::UnixListener},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

mod cache;
mod serve;
pub(crate) use cache::stage_cache;
#[cfg(test)]
pub(crate) use cache::stage_cache_through_application_bridge;
use serve::serve_request;

const MESSAGE_LIMIT: usize = 65_536;
const CACHE_HEADER_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(super) struct SessionBinding {
    pub session_id: String,
    pub capability_id: String,
    pub task_id: String,
    pub workspace_id: String,
    pub access: String,
    pub target_id: String,
    pub target_arch: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ToolRequest {
    session_id: String,
    capability_id: String,
    task_id: String,
    workspace_id: String,
    access: String,
    command: String,
    timeout_seconds: u64,
    #[serde(default)]
    diagnostic_strategy: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RetryExpiryRequest {
    session_id: String,
    capability_id: String,
    task_id: String,
    workspace_id: String,
    access: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CacheStageRequest {
    session_id: String,
    capability_id: String,
    task_id: String,
    workspace_id: String,
    access: String,
    target_id: String,
    target_arch: String,
    dependency_request_id: String,
    cache_ref: crate::execution::contract::DependencyCacheRefV1,
    manifest: crate::harness::resource_bridge::CacheSnapshotManifest,
    archive_bytes: usize,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DependencyRelayStart {
    session_id: String,
    capability_id: String,
    task_id: String,
    workspace_id: String,
    access: String,
    need: crate::harness::DependencyNeed,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PlannerReferenceRequest {
    session_id: String,
    capability_id: String,
    task_id: String,
    workspace_id: String,
    access: String,
    planner_binding: crate::artifacts::reference_selection::PlannerReferenceBinding,
    offset: usize,
}

pub(super) type PlannerReferenceResponse =
    crate::artifacts::reference_selection::PlannerReferenceChunk;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DependencyRelayStartResponse {
    pub(crate) request: crate::execution::remote::dependency::DependencyRelayRequestV1,
    pub(crate) broker_response: serde_json::Value,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum BridgeRequest {
    RetryExpiry(RetryExpiryRequest),
    PlannerReference(PlannerReferenceRequest),
    CacheStage(Box<CacheStageRequest>),
    DependencyStart(DependencyRelayStart),
    Tool(ToolRequest),
}

#[derive(Deserialize, Serialize)]
pub(super) struct ToolResponse {
    pub(super) stdout: String,
    pub(super) stderr: String,
    pub(super) exit_code: Option<i32>,
    pub(super) is_error: bool,
}

pub(super) struct SessionBridge {
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
    pub binding: SessionBinding,
    socket_path: PathBuf,
    planner_reference: Option<Arc<crate::artifacts::reference_selection::PlannerReferenceLease>>,
    check_handoff: Option<super::ImplementationCheckHandoffBuffer>,
}

impl SessionBridge {
    pub fn start(
        scratch: &Path,
        session: Arc<ExecutionSession>,
        task_id: String,
        access: String,
        cancel: Arc<AtomicBool>,
        resource_bridge: Option<Arc<crate::harness::resource_bridge::ResourceBridge>>,
        planner_reference: Option<
            Arc<crate::artifacts::reference_selection::PlannerReferenceLease>,
        >,
    ) -> anyhow::Result<Self> {
        let socket_path = scratch.join("e.sock");
        anyhow::ensure!(
            socket_path.as_os_str().as_encoded_bytes().len() <= 107,
            "Kool.ad/e private session path is too long for a Unix socket"
        );
        let _ = std::fs::remove_file(&socket_path);
        let listener = UnixListener::bind(&socket_path)?;
        std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        let workspace = session.workspace();
        let binding = SessionBinding {
            session_id: uuid::Uuid::new_v4().hyphenated().to_string(),
            capability_id: uuid::Uuid::new_v4().hyphenated().to_string(),
            task_id,
            workspace_id: format!(
                "{}:{}:{}",
                workspace.project_id, workspace.task_id, workspace.source_sha
            ),
            access,
            target_id: session.target_id().to_owned(),
            target_arch: session.cache_target_arch(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let thread_binding = binding.clone();
        let thread_resource_bridge = resource_bridge;
        let check_handoff = (binding.access == "implementation")
            .then(|| super::ImplementationCheckHandoff::bridge_buffer(&binding.workspace_id))
            .flatten();
        if let Some(handoff) = &check_handoff {
            crate::harness::execution_security::activate_implementation_retry_session(
                handoff,
                &binding.session_id,
            );
        }
        let thread_check_handoff = check_handoff.clone();
        let thread_planner_reference = planner_reference.clone();
        let worker = thread::Builder::new()
            .name("koolade-execution-session".into())
            .spawn(move || {
                while !thread_stop.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = serve_request(
                                stream,
                                &session,
                                &thread_binding,
                                &cancel,
                                thread_resource_bridge.as_deref(),
                                thread_check_handoff.as_ref(),
                                thread_planner_reference.as_deref(),
                            );
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(20));
                        }
                        Err(_) => break,
                    }
                }
            })
            .inspect_err(|_error| {
                if let Some(handoff) = &check_handoff {
                    crate::harness::execution_security::deactivate_implementation_retry_session(
                        handoff,
                        &binding.session_id,
                    );
                }
            })?;
        Ok(Self {
            stop,
            worker: Some(worker),
            binding,
            socket_path,
            planner_reference,
            check_handoff,
        })
    }
}

impl SessionBridge {
    pub fn planner_reference(
        &self,
    ) -> Option<&crate::artifacts::reference_selection::PlannerReferenceLease> {
        self.planner_reference.as_deref()
    }
}

impl Drop for SessionBridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if let Some(handoff) = &self.check_handoff {
            crate::harness::execution_security::deactivate_implementation_retry_session(
                handoff,
                &self.binding.session_id,
            );
        }
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

mod client;
pub(crate) use client::request_dependency;
pub(super) use client::{
    call, call_with_strategy, expire_retry_for_session, request_planner_reference,
};

#[cfg(test)]
#[path = "session_bridge/teardown_tests.rs"]
mod teardown_tests;

#[cfg(test)]
#[path = "session_bridge/response_timeout_tests.rs"]
mod response_timeout_tests;
