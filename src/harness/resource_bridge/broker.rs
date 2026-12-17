//! Local socket lifecycle and request coordination for mediated resources.
mod cache_locks;
mod cache_setup;
mod client;
mod concurrency;
mod context;
mod dependency_flow;
mod factory;
mod guards;
mod lifecycle;
mod remote;
mod server;
#[cfg(test)]
mod test_support;

#[cfg(test)]
pub(super) use test_support::{
    start_with_state_root_and_cargo_operations_for_target,
    start_with_state_root_and_npm_operations, start_with_state_root_and_pip_operations,
};

use super::{set_private_dir, set_private_file};
use crate::harness::DependencyRequest;
use cache_setup::BrokerCaches;
use concurrency::{acquire_request_slot, reap_finished_requests};
use context::BrokerContext;
use guards::{InFlightRequest, TemporaryDirectoryGuard};
use std::{
    collections::HashMap,
    fs, io,
    os::unix::fs::MetadataExt,
    os::unix::net::UnixListener,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

pub(crate) struct ResourceBridge {
    socket: PathBuf,
    socket_identity: (u64, u64),
    task_id: Option<String>,
    cache_dir: PathBuf,
    #[cfg(test)]
    npm_cache: PathBuf,
    #[cfg(test)]
    cargo_cache: PathBuf,
    #[cfg(test)]
    pip_cache: PathBuf,
    #[cfg(test)]
    go_cache: PathBuf,
    pending_attention: Arc<Mutex<Option<String>>>,
    pending_dependency: Arc<Mutex<Vec<DependencyRequest>>>,
    issued_cache_refs:
        Arc<Mutex<HashMap<String, crate::execution::contract::DependencyCacheRefV1>>>,
    restore_receipt_revisions: Arc<Mutex<HashMap<String, u64>>>,
    progress: std::sync::mpsc::Sender<crate::harness::LiveProgress>,
    execution_session: Arc<Mutex<Option<Arc<crate::execution::session::ExecutionSession>>>>,
    cancel: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    admission_stop: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
    requests: Arc<Mutex<Vec<thread::JoinHandle<()>>>>,
    temp: PathBuf,
}

impl ResourceBridge {
    #[cfg(test)]
    pub(crate) fn start(
        worktree: &Path,
        task_id: Option<&str>,
        progress: std::sync::mpsc::Sender<crate::harness::LiveProgress>,
        cancel: Arc<AtomicBool>,
    ) -> anyhow::Result<Self> {
        Self::start_inner(
            worktree,
            None,
            None,
            task_id,
            progress,
            cancel,
            &crate::persistence::state_root(),
            None,
            None,
            None,
            None,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn start_inner(
        worktree: &Path,
        dependency_root: Option<&Path>,
        runtime_source: Option<&Path>,
        task_id: Option<&str>,
        progress: std::sync::mpsc::Sender<crate::harness::LiveProgress>,
        cancel: Arc<AtomicBool>,
        state_root: &Path,
        npm_operations: Option<Arc<super::npm::SharedPreparationOperations>>,
        cargo_operations: Option<Arc<super::cargo::SharedPreparationOperations>>,
        pip_operations: Option<Arc<super::pip::SharedPreparationOperations>>,
        go_operations: Option<Arc<super::go::SharedPreparationOperations>>,
        before_authorized: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> anyhow::Result<Self> {
        let worktree = worktree.canonicalize()?;
        anyhow::ensure!(
            worktree.is_dir(),
            "Resource broker worktree is not a directory"
        );
        let dependency_root = dependency_root.unwrap_or(&worktree).canonicalize()?;
        anyhow::ensure!(
            dependency_root.is_dir() && dependency_root.starts_with(&worktree),
            "Resource broker dependency root must be inside the task repository"
        );
        let dependency_relative_root = dependency_root
            .strip_prefix(&worktree)?
            .to_string_lossy()
            .replace('\\', "/");
        let dependency_relative_root = if dependency_relative_root.is_empty() {
            ".".to_owned()
        } else {
            dependency_relative_root
        };
        let private_configuration = worktree.join(".git").try_exists()?
            && !crate::harness::runtime_config::paths_with_source(&worktree, runtime_source)?
                .is_empty();
        let baseline_commit = super::dependency::baseline_commit(&worktree);
        let temp = crate::persistence::temporary_root()?.join(format!(
            "r-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..20]
        ));
        fs::create_dir(&temp)?;
        let mut temp_guard = TemporaryDirectoryGuard::new(temp.clone());
        set_private_dir(&temp)?;
        let cache_dir = temp.join("files");
        fs::create_dir(&cache_dir)?;
        set_private_dir(&cache_dir)?;
        let caches = BrokerCaches::create(&temp, state_root, &worktree)?;
        let socket = temp.join("s");
        anyhow::ensure!(
            socket.as_os_str().as_encoded_bytes().len() <= 107,
            "Kool.ad/e resource bridge path is too long for a Unix socket"
        );
        let listener = UnixListener::bind(&socket)?;
        set_private_file(&socket)?;
        let socket_metadata = fs::symlink_metadata(&socket)?;
        let socket_identity = (socket_metadata.dev(), socket_metadata.ino());
        listener.set_nonblocking(true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let admission_stop = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(AtomicBool::new(false));
        let thread_admission_stop = admission_stop.clone();
        let thread_failed = failed.clone();
        let attention = Arc::new(Mutex::new(None));
        let pending_dependency = Arc::new(Mutex::new(Vec::new()));
        let issued_cache_refs = Arc::new(Mutex::new(HashMap::new()));
        let restore_receipt_revisions = Arc::new(Mutex::new(HashMap::new()));
        let execution_session = Arc::new(Mutex::new(None));
        let request_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let in_flight_requests = Arc::new(AtomicUsize::new(0));
        let downloaded_bytes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let thread_attention = attention.clone();
        let thread_dependency = pending_dependency.clone();
        let thread_issued_cache_refs = issued_cache_refs.clone();
        let thread_restore_receipt_revisions = restore_receipt_revisions.clone();
        let thread_execution_session = execution_session.clone();
        let thread_task_id = task_id.map(str::to_owned);
        let thread_baseline_commit = baseline_commit.clone();
        let thread_progress = progress.clone();
        let thread_cancel = cancel.clone();
        let thread_stop_signal = stop.clone();
        let thread_request_count = request_count.clone();
        let thread_in_flight_requests = in_flight_requests.clone();
        let thread_downloaded_bytes = downloaded_bytes.clone();
        let thread_resource_dir = cache_dir.clone();
        let thread_npm_cache = caches.npm.clone();
        let thread_npm_snapshot = caches.npm_snapshot.clone();
        let thread_npm_cache_gate = caches.npm_gate.clone();
        let thread_npm_operations = npm_operations;
        let thread_cargo_operations = cargo_operations;
        let thread_pip_operations = pip_operations;
        let thread_go_operations = go_operations;
        let thread_before_authorized = before_authorized;
        let thread_cargo_cache = caches.cargo.clone();
        let thread_cargo_cache_gate = caches.cargo_gate.clone();
        let thread_pip_cache = caches.pip.clone();
        let thread_pip_snapshot = caches.pip_snapshot.clone();
        let thread_pip_cache_gate = caches.pip_gate.clone();
        let thread_go_cache = caches.go.clone();
        let thread_go_snapshot = caches.go_snapshot.clone();
        let thread_go_cache_gate = caches.go_gate.clone();
        let thread_worktree = worktree.clone();
        let thread_dependency_root = dependency_root.clone();
        let thread_dependency_relative_root = dependency_relative_root.clone();
        let thread_requests = Arc::new(Mutex::new(Vec::new()));
        let accepting_requests = thread_requests.clone();
        let worker = thread::spawn(move || {
            while !thread_admission_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((client, _)) => {
                        reap_finished_requests(&accepting_requests, &thread_failed);
                        if !acquire_request_slot(&thread_in_flight_requests) {
                            thread_failed.store(true, Ordering::Relaxed);
                            drop(client);
                            continue;
                        }
                        let in_flight_requests = thread_in_flight_requests.clone();
                        let baseline_commit = thread_baseline_commit.clone();
                        let resource_dir = thread_resource_dir.clone();
                        let worktree = thread_worktree.clone();
                        let dependency_root = thread_dependency_root.clone();
                        let dependency_relative_root = thread_dependency_relative_root.clone();
                        let attention = thread_attention.clone();
                        let dependency = thread_dependency.clone();
                        let issued_cache_refs = thread_issued_cache_refs.clone();
                        let restore_receipt_revisions = thread_restore_receipt_revisions.clone();
                        let execution_session = thread_execution_session
                            .lock()
                            .ok()
                            .and_then(|session| session.clone());
                        let task_id = thread_task_id.clone();
                        let progress = thread_progress.clone();
                        let cancel = thread_cancel.clone();
                        let stop = thread_stop_signal.clone();
                        let request_count = thread_request_count.clone();
                        let downloaded_bytes = thread_downloaded_bytes.clone();
                        let npm_cache = thread_npm_cache.clone();
                        let npm_snapshot = thread_npm_snapshot.clone();
                        let npm_cache_gate = thread_npm_cache_gate.clone();
                        let npm_operations = thread_npm_operations.clone();
                        let cargo_operations = thread_cargo_operations.clone();
                        let pip_operations = thread_pip_operations.clone();
                        let go_operations = thread_go_operations.clone();
                        let before_authorized = thread_before_authorized.clone();
                        let request_failed = thread_failed.clone();
                        let cargo_cache = thread_cargo_cache.clone();
                        let cargo_cache_gate = thread_cargo_cache_gate.clone();
                        let pip_cache = thread_pip_cache.clone();
                        let pip_snapshot = thread_pip_snapshot.clone();
                        let pip_cache_gate = thread_pip_cache_gate.clone();
                        let go_cache = thread_go_cache.clone();
                        let go_snapshot = thread_go_snapshot.clone();
                        let go_cache_gate = thread_go_cache_gate.clone();
                        let request_worker = thread::spawn(move || {
                            let _in_flight = InFlightRequest::start(in_flight_requests);
                            let context = BrokerContext {
                                worktree: &worktree,
                                dependency_root: &dependency_root,
                                dependency_relative_root: &dependency_relative_root,
                                execution_session,
                                private_configuration,
                                resource_dir: &resource_dir,
                                npm_cache: &npm_cache,
                                npm_snapshot: &npm_snapshot,
                                cargo_cache: &cargo_cache,
                                pip_cache: &pip_cache,
                                pip_snapshot: &pip_snapshot,
                                go_cache: &go_cache,
                                go_snapshot: &go_snapshot,
                                npm_operations: npm_operations.as_deref(),
                                cargo_operations: cargo_operations.as_deref(),
                                pip_operations: pip_operations.as_deref(),
                                go_operations: go_operations.as_deref(),
                                attention: &attention,
                                dependency: &dependency,
                                issued_cache_refs: &issued_cache_refs,
                                restore_receipt_revisions: &restore_receipt_revisions,
                                task_id: task_id.as_deref(),
                                baseline_commit: baseline_commit.as_deref(),
                                progress: &progress,
                                cancel: &cancel,
                                stop: &stop,
                                request_count: &request_count,
                                downloaded_bytes: &downloaded_bytes,
                                before_authorized: before_authorized.as_deref(),
                                npm_cache_gate: &npm_cache_gate,
                                cargo_cache_gate: &cargo_cache_gate,
                                pip_cache_gate: &pip_cache_gate,
                                go_cache_gate: &go_cache_gate,
                            };
                            if server::serve(client, &context).is_err() {
                                request_failed.store(true, Ordering::Relaxed);
                            }
                        });
                        if let Ok(mut workers) = accepting_requests.lock() {
                            workers.push(request_worker);
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => {
                        thread_failed.store(true, Ordering::Relaxed);
                        break;
                    }
                }
            }
            // A connected request that was still queued when admission closed
            // has an unknown outcome and must prevent successful completion.
            match listener.accept() {
                Ok(_) => match thread_attention.lock() {
                    Ok(mut pending) => {
                        if pending.is_none() {
                            *pending = Some(
                                "A resource request was still queued when the worker exited."
                                    .into(),
                            );
                        }
                    }
                    Err(_) => thread_failed.store(true, Ordering::Relaxed),
                },
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => thread_failed.store(true, Ordering::Relaxed),
            }
        });
        let bridge = Self {
            socket,
            socket_identity,
            task_id: task_id.map(str::to_owned),
            cache_dir,
            #[cfg(test)]
            npm_cache: caches.npm,
            #[cfg(test)]
            cargo_cache: caches.cargo,
            #[cfg(test)]
            pip_cache: caches.pip,
            #[cfg(test)]
            go_cache: caches.go,
            pending_attention: attention,
            pending_dependency,
            issued_cache_refs,
            restore_receipt_revisions,
            progress,
            execution_session,
            cancel,
            stop,
            admission_stop,
            failed,
            worker: Mutex::new(Some(worker)),
            requests: thread_requests,
            temp,
        };
        temp_guard.disarm();
        Ok(bridge)
    }
}
