use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use super::super::request::PreparedRequest;
use super::reviewer;
use crate::{
    execution::{
        contract::{ExecutionModeV1, ResourceBudgetV1},
        docker::{
            images::{ImageLock, RuntimeProfile},
            qa_container::QaArtifactMount,
        },
        session::ExecutionSession,
    },
    runtime_qa::{
        QaPlatform, QaScenarioV1, QaTargetAuthorization, RuntimeQaOrchestrator, RuntimeQaStore,
    },
};

mod artifacts;
#[cfg(target_os = "linux")]
mod computer_guest;
mod execution;
use artifacts::prepare_dispatch_artifacts;
pub(in crate::app::root::tick::activity::runtime_qa) use execution::desktop_artifact_executable;
#[cfg(test)]
mod rootless_dispatch;

#[cfg(test)]
pub(crate) use rootless_dispatch::{
    RootlessDesktopDispatch, RootlessTaskQaDispatch, prepare_rootless_desktop_dispatch,
    prepare_rootless_task_qa_dispatch,
};

#[allow(clippy::too_many_arguments)] // Keep the request, task claim, reviewer, cancellation, and optional host capability explicit at the worker boundary.
pub(super) fn run(
    prepared: PreparedRequest,
    scenarios: Vec<QaScenarioV1>,
    execution_target: crate::runtime_qa::QaExecutionTargetV1,
    approval_task_revision: u64,
    claimed_task_revision: u64,
    harness: Box<dyn crate::harness::AiHarness>,
    store_root: PathBuf,
    cancelled: Arc<AtomicBool>,
    mut docker_cancel: tokio::sync::watch::Receiver<bool>,
    _progress: std::sync::mpsc::Sender<crate::harness::LiveProgress>,
    computer_use: Option<super::super::ComputerQaRuntimeContextV1>,
) -> Result<(), String> {
    #[cfg(not(target_os = "linux"))]
    let _ = (approval_task_revision, claimed_task_revision);
    let (request, artifact_upload) = prepare_dispatch_artifacts(&prepared, execution_target)?;
    if execution_target == crate::runtime_qa::QaExecutionTargetV1::ComputerUseGuest {
        #[cfg(target_os = "linux")]
        {
            let computer_use = computer_use.ok_or_else(|| {
            "Computer QA is unavailable because the app-owned consent and disposable guest context is missing".to_owned()
        })?;
            let store = RuntimeQaStore::new(store_root);
            return computer_guest::run(
                &prepared,
                &request,
                approval_task_revision,
                claimed_task_revision,
                &scenarios,
                &artifact_upload,
                harness,
                &store,
                cancelled,
                computer_use,
            );
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = computer_use;
            return Err(
                "Computer QA guest dispatch is supported only on the trusted Linux host".into(),
            );
        }
    }
    let store = RuntimeQaStore::new(store_root);
    let profile = profile_for_platforms(&request.relevant_platforms)?;
    let resources = ResourceBudgetV1 {
        cpu_millis: 2_000,
        memory_bytes: 4 * 1024 * 1024 * 1024,
        process_count: 128,
        temporary_disk_bytes: 2 * 1024 * 1024 * 1024,
        output_bytes: 64 * 1024 * 1024,
    };
    let session = ExecutionSession::connect_local(
        prepared.workspace.clone(),
        &prepared.task_clone,
        ExecutionModeV1::RuntimeQa,
        profile,
        resources.clone(),
    )
    .map_err(|error| {
        format!(
            "isolated Runtime QA Docker session is unavailable: {}",
            error.message
        )
    })?;
    let architecture = session.cache_target_arch().ok_or_else(|| {
        "selected QA image architecture is not in the reviewed image lock".to_owned()
    })?;
    let dependency_cache_store = crate::execution::DependencyCacheSnapshotStore::new(
        crate::persistence::state_root().join("runtime-qa-dependency-caches"),
    );
    let mut dependency_caches = Vec::new();
    let requested_dependency_ids = request
        .dependency_cache_refs
        .iter()
        .map(|dependency| dependency.dependency_request_id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let mut selected_dependency_ids = std::collections::BTreeSet::new();
    for dependency in &request.dependency_cache_refs {
        if crate::execution::docker::discovery::parse_architecture(
            &dependency.cache_ref.target_arch,
        ) != Some(architecture.as_str())
        {
            continue;
        }
        if !selected_dependency_ids.insert(dependency.dependency_request_id.as_str()) {
            return Err(
                "multiple prepared dependency caches match the selected QA architecture".into(),
            );
        }
        let snapshot = dependency_cache_store
            .get(&dependency.dependency_request_id, &dependency.cache_ref)
            .map_err(|_| {
                format!(
                    "prepared dependency cache for request `{}` is unavailable or failed integrity validation",
                    dependency.dependency_request_id
                )
            })?;
        dependency_caches.push(snapshot);
    }
    if selected_dependency_ids != requested_dependency_ids {
        return Err(
            "a prepared dependency cache is unavailable for the selected QA image architecture"
                .into(),
        );
    }
    let lock = ImageLock::bundled().map_err(|error| error.message)?;
    let qa_image = lock
        .select(profile, &architecture)
        .map_err(|error| error.message)?;
    if request.runtime_image_digest.as_deref() != Some(qa_image.digest.as_str()) {
        return Err(
            "selected Runtime QA image digest differs from the immutable request identity".into(),
        );
    }
    let artifact_mount = QaArtifactMount::inspect(&prepared.task_clone, "/workspace")
        .map_err(|error| error.message)?;
    match profile {
        RuntimeProfile::BrowserQa => execution::run_service(
            &session,
            &prepared,
            &request,
            &scenarios,
            &artifact_upload,
            artifact_mount,
            &resources,
            &qa_image,
            architecture,
            &dependency_caches,
            &store,
            harness,
            &mut docker_cancel,
            cancelled,
        ),
        RuntimeProfile::DesktopQa => execution::run_desktop(
            &session,
            &prepared,
            &request,
            &scenarios,
            &artifact_upload,
            artifact_mount,
            &resources,
            &qa_image,
            &dependency_caches,
            &store,
            harness,
            &mut docker_cancel,
            cancelled,
        ),
        _ => unreachable!(),
    }
}

fn profile_for_platforms(platforms: &[QaPlatform]) -> Result<RuntimeProfile, String> {
    match platforms {
        [QaPlatform::Web | QaPlatform::HeadlessService] => Ok(RuntimeProfile::BrowserQa),
        [QaPlatform::LinuxDesktop] => Ok(RuntimeProfile::DesktopQa),
        _ => Err("runtime QA request has no single supported platform".into()),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_reviewed(
    request: &crate::runtime_qa::QaRunRequestV1,
    functional_test_evidence: &[crate::runtime_qa::QaFunctionalTestEvidenceV1],
    scenarios: &[QaScenarioV1],
    authorization: QaTargetAuthorization<'_>,
    mut driver: impl crate::runtime_qa::QaScenarioDriver,
    harness: Box<dyn crate::harness::AiHarness>,
    workspace: &crate::execution::contract::WorkspaceRef,
    task_clone: &std::path::Path,
    store: &RuntimeQaStore,
    cancelled: Arc<AtomicBool>,
) -> Result<(), String> {
    let reviewer_run = uuid::Uuid::new_v4().hyphenated().to_string();
    let reviewer_session = uuid::Uuid::new_v4().hyphenated().to_string();
    let prompt = reviewer::manifest(request, scenarios, &reviewer_run, &reviewer_session)?;
    let mut reviewer_call =
        |evidence: &crate::runtime_qa::QaEvidenceManifestV1,
         candidate: &crate::runtime_qa::QaResultV1,
         screenshots: &[crate::runtime_qa::QaScreenshotArtifactV1]| {
            if cancelled.load(Ordering::Acquire) {
                return Err("runtime QA was cancelled before independent review".into());
            }
            reviewer::execute(reviewer::ReviewInputs {
                harness: harness.as_ref(),
                request,
                scenarios,
                evidence,
                candidate,
                screenshots,
                workspace,
                task_clone,
                reviewer_run: &reviewer_run,
                reviewer_session: &reviewer_session,
                cancelled: Arc::clone(&cancelled),
            })
        };
    let orchestrator = RuntimeQaOrchestrator::new(store);
    let (_result, _receipt) = orchestrator.execute_reviewed(
        crate::runtime_qa::QaExecutionContext {
            request,
            functional_test_evidence,
            scenarios,
            authorization,
            driver: &mut driver,
            reviewer_execution_id: &reviewer_run,
            reviewer_session_id: &reviewer_session,
            prompt,
        },
        &mut reviewer_call,
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "run/tests.rs"]
mod tests;
