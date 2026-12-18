use super::*;
use crate::artifacts::planning_store::PlanningStore;

mod remote_recovery;
#[cfg(test)]
pub(crate) use remote_recovery::original_worker_state;

pub(crate) struct ProjectStartRequest {
    pub(crate) planning_store: PlanningStore,
    pub(crate) state_root: PathBuf,
    pub(crate) code_root: PathBuf,
    pub(crate) target_repo: PathBuf,
    pub(crate) ticket: String,
    pub(crate) policy: super::StartPolicy,
    pub(crate) user_context: Option<crate::core::planning_work::ValidatedTaskDirections>,
    pub(crate) harness: Box<dyn AiHarness>,
    pub(crate) claim_request: crate::core::task_claim::ClaimRequest,
    pub(crate) computer_use: Option<ComputerUseRunContext>,
}

pub struct Controller {
    #[cfg(test)]
    pub(super) _keep_alive: Option<Sender<Event>>,
    rx: Receiver<Event>,
    cancel: Arc<AtomicBool>,
    auto_publish_gate: Arc<AtomicBool>,
}
impl Controller {
    #[cfg(test)]
    pub(crate) fn idle_fixture() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            _keep_alive: Some(tx),
            rx,
            cancel: Arc::new(AtomicBool::new(false)),
            auto_publish_gate: Arc::new(AtomicBool::new(false)),
        }
    }
    #[cfg(test)]
    pub(crate) fn completed_fixture(result: Implementation) -> Self {
        let (tx, rx) = mpsc::channel();
        tx.send(Event::Done(Box::new(Ok(result))))
            .expect("fixture controller receiver is connected");
        Self {
            _keep_alive: Some(tx),
            rx,
            cancel: Arc::new(AtomicBool::new(false)),
            auto_publish_gate: Arc::new(AtomicBool::new(false)),
        }
    }
    #[cfg(test)]
    pub(crate) fn failed_fixture(error: Failure) -> Self {
        let (tx, rx) = mpsc::channel();
        tx.send(Event::Done(Box::new(Err(error))))
            .expect("fixture controller receiver is connected");
        Self {
            _keep_alive: Some(tx),
            rx,
            cancel: Arc::new(AtomicBool::new(false)),
            auto_publish_gate: Arc::new(AtomicBool::new(false)),
        }
    }
    #[cfg(test)]
    pub(crate) fn cancellation_requested(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
    pub(crate) fn start_project_with_store_and_policy_and_claim_request(
        request: ProjectStartRequest,
    ) -> Self {
        let ProjectStartRequest {
            planning_store,
            state_root,
            code_root,
            target_repo,
            ticket,
            policy,
            user_context,
            harness,
            claim_request,
            computer_use,
        } = request;
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let auto_publish_gate = Arc::new(AtomicBool::new(
            policy.publication_mode == PublicationMode::AutoPublish,
        ));
        let worker_publish_gate = auto_publish_gate.clone();
        let previous_revision =
            super::load_activity_for_task(&state_root, &ticket, Some(claim_request.task_uid()))
                .map(|progress| progress.checklist_revision)
                .unwrap_or_default();
        let checklist_epoch =
            checklist_revision_epoch(chrono::Utc::now().timestamp_millis(), previous_revision);
        std::thread::spawn(move || {
            if worker_cancel.load(Ordering::SeqCst) {
                let _ = tx.send(Event::Done(Box::new(Err(Failure::new(
                    FailureKind::Other,
                    RecoveryDisposition::ExplicitResume,
                    "Implementation was canceled before its local task fence was acquired.",
                )))));
                return;
            }
            let claim_lease = match claim_request.acquire() {
                Ok(lease) => Some(crate::core::task_claim::ClaimLeaseHandle::new(lease)),
                Err(mut error) => {
                    let settled = !worker_cancel.load(Ordering::SeqCst)
                        && remote_recovery::observe(
                            &planning_store,
                            &claim_request,
                            &worker_cancel,
                            &mut error,
                        );
                    if settled {
                        let _ = tx.send(Event::RemoteSettled);
                    } else {
                        let _ = tx.send(Event::ClaimBlocked(Box::new(error)));
                    }
                    return;
                }
            };
            if worker_cancel.load(Ordering::SeqCst) {
                drop(claim_lease);
                let _ = tx.send(Event::Done(Box::new(Err(Failure::new(
                    FailureKind::Other,
                    RecoveryDisposition::ExplicitResume,
                    "Implementation was canceled while acquiring its local task fence.",
                )))));
                return;
            }
            let (progress, updates) = mpsc::channel::<LiveProgress>();
            let fwd = tx.clone();
            let forward = std::thread::spawn(move || {
                for mut p in updates {
                    p.checklist_revision = if p.checklist_revision == 0 {
                        0
                    } else {
                        checklist_epoch.saturating_add(p.checklist_revision)
                    };
                    let _ = fwd.send(Event::Progress(Box::new(p)));
                }
            });
            let result = run_with_code_root_and_task_repo_options(
                &planning_store,
                &state_root,
                &code_root,
                &target_repo,
                &ticket,
                RunOptions {
                    harness: harness.as_ref(),
                    cancel: worker_cancel,
                    progress,
                    gh: "gh",
                    publication_mode: policy.publication_mode,
                    require_independent_checks: policy.require_independent_checks,
                    user_context: user_context.as_ref().map(|context| context.text.as_str()),
                    latest_decision_uid: user_context
                        .as_ref()
                        .map(|context| context.latest_decision_uid.as_str()),
                    validated_direction: user_context
                        .as_ref()
                        .map(|context| &context.latest_direction),
                    auto_publish_gate: Some(worker_publish_gate),
                    claim_lease,
                    computer_use,
                },
            );
            let _ = forward.join();
            let _ = tx.send(Event::Done(Box::new(
                result.map_err(|error| Failure::from_error(&error)),
            )));
        });
        Self {
            rx,
            cancel,
            auto_publish_gate,
            #[cfg(test)]
            _keep_alive: None,
        }
    }
    pub fn poll(&self) -> Option<Event> {
        match self.rx.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Event::Done(Box::new(Err(Failure::new(
                    FailureKind::Other,
                    RecoveryDisposition::ExplicitResume,
                    "Implementation worker stopped without a result. Work is preserved; inspect the task failure and Resume implementation.",
                )))))
            }
        }
    }
    pub fn request_cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn disable_automatic_publication(&self) {
        self.auto_publish_gate.store(false, Ordering::SeqCst);
    }
}

fn checklist_revision_epoch(now_ms: i64, previous_revision: u64) -> u64 {
    let time_revision = (now_ms.max(0) as u64) << 20;
    time_revision.max(previous_revision)
}

impl Drop for Controller {
    fn drop(&mut self) {
        self.request_cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::checklist_revision_epoch;

    #[test]
    fn checklist_resume_revision_exceeds_durable_revision_even_if_clock_does_not_advance() {
        for now_ms in [1_000, -1] {
            let previous = 2_000_000;
            let epoch = checklist_revision_epoch(now_ms, previous);
            assert!(epoch.saturating_add(1) > previous);
        }
    }
}
