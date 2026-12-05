use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::core::state::PlannerState;
use crate::domain::Authority;
use crate::harness::{AiHarness, LiveProgress};

use super::execute::{RunOptions, TaskReplyGuard, run_turn_mode};
use super::{TurnEvt, TurnInputs, TurnOutcome, configured_turn_timeout};

/// Lifetime handle for one running turn; polled from the UI tick loop.
pub struct TurnController {
    pub author_run_id: String,
    pub author_session_id: String,
    pub specification_chat: Option<crate::core::specification_chat::Request>,
    rx: Receiver<TurnEvt>,
    /// Held (deliberately unread) so the channel stays open while a turn runs.
    #[allow(dead_code)]
    keepalive: Option<Sender<TurnEvt>>,
    pub cancel_flag: Arc<AtomicBool>,
    pub(super) worker: Option<JoinHandle<()>>,
}

struct TaskReplyContext {
    chat_slug: String,
    task_key: String,
    user_message_id: String,
    reply_claim_id: Option<String>,
    expected_feature_uid: Option<String>,
}

impl TurnController {
    pub fn start(inputs: TurnInputs, harness: Box<dyn AiHarness>) -> TurnController {
        Self::start_scoped(inputs, harness, None)
    }

    pub fn start_scoped(
        inputs: TurnInputs,
        harness: Box<dyn AiHarness>,
        task: Option<String>,
    ) -> TurnController {
        Self::start_mode(inputs, harness, task, false, None)
    }

    pub fn start_task_reply(
        inputs: TurnInputs,
        harness: Box<dyn AiHarness>,
        task: Option<String>,
        chat_slug: String,
        user_message_id: String,
        reply_claim_id: Option<String>,
    ) -> TurnController {
        let Some(task_key) = task.clone() else {
            return Self::start_scoped(inputs, harness, task);
        };
        let expected_feature_uid = super::execute::task_feature_uid(&inputs.state, &task_key);
        Self::start_mode(
            inputs,
            harness,
            task,
            false,
            Some(TaskReplyContext {
                chat_slug,
                task_key,
                user_message_id,
                reply_claim_id,
                expected_feature_uid,
            }),
        )
    }

    pub fn start_read_only(
        inputs: TurnInputs,
        harness: Box<dyn AiHarness>,
        task: Option<String>,
    ) -> TurnController {
        Self::start_mode(inputs, harness, task, true, None)
    }

    fn start_mode(
        inputs: TurnInputs,
        harness: Box<dyn AiHarness>,
        task: Option<String>,
        read_only: bool,
        task_reply: Option<TaskReplyContext>,
    ) -> TurnController {
        let specification_chat = inputs.specification_chat.clone();
        let (evt_tx, evt_rx) = channel();
        let (act_tx, act_rx) = channel::<LiveProgress>();
        let cancel = Arc::new(AtomicBool::new(false));
        let author_run_id = uuid::Uuid::new_v4().hyphenated().to_string();
        let author_session_id = uuid::Uuid::new_v4().hyphenated().to_string();

        // Forward snapshots in order and drain them before sending Done.
        let forwarder = {
            let fwd = evt_tx.clone();
            std::thread::spawn(move || {
                let mut last = LiveProgress::default();
                for line in act_rx {
                    if line == last {
                        continue;
                    }
                    last = line.clone();
                    if fwd.send(TurnEvt::Progress(Box::new(line))).is_err() {
                        break;
                    }
                }
            })
        };

        let worker_cancel = cancel.clone();
        let worker_evt_tx = evt_tx.clone();
        let worker_author = (author_run_id.clone(), author_session_id.clone());
        let worker = std::thread::spawn(move || {
            let budget = configured_turn_timeout();
            let began = Instant::now();
            let mut inputs = inputs;
            if read_only && inputs.specification_chat.is_none() {
                inputs.user_message = format!(
                    "Clarification only: answer briefly without changing project state or treating this as a submitted decision.\n\n{}",
                    inputs.user_message
                );
            }
            let reply_guard = task_reply.as_ref().map(|reply| TaskReplyGuard {
                chat_slug: reply.chat_slug.as_str(),
                task_key: reply.task_key.as_str(),
                message_id: reply.user_message_id.as_str(),
                claim_id: reply.reply_claim_id.as_deref(),
                expected_feature_uid: reply.expected_feature_uid.as_deref(),
            });
            let run = |inputs: &TurnInputs, timeout| {
                run_turn_mode(
                    inputs,
                    &*harness,
                    &worker_cancel,
                    act_tx.clone(),
                    RunOptions {
                        author: Some((&worker_author.0, &worker_author.1)),
                        task: task.as_deref(),
                        task_reply_guard: reply_guard,
                        timeout,
                        read_only,
                    },
                )
            };
            let mut outcome = run(&inputs, budget);
            // Independent chats may finish against the same base. Re-plan
            // against current artifacts after contention; never apply a stale
            // replacement or ask the user to repeat already saved input.
            for _ in 0..3 {
                let drift = matches!(&outcome, TurnOutcome::Rejected { problems, .. }
                    if problems.iter().any(|p| p.starts_with("Planning files changed on disk")));
                if !drift || worker_cancel.load(Ordering::SeqCst) {
                    break;
                }
                let Some(remaining) = budget.checked_sub(began.elapsed()).filter(|d| !d.is_zero())
                else {
                    break;
                };
                let Ok(mut current) = PlannerState::load_with_store(
                    &inputs.state.repo_root,
                    &inputs.state.planning_store,
                ) else {
                    break;
                };
                if inputs.purpose == crate::core::workflow::TurnPurpose::Interview
                    && let Some(target) = &inputs.state.active_feature
                    && inputs.comparison_feature.as_ref() == Some(&target.0)
                {
                    if !current.active_features.contains(target) {
                        break;
                    }
                    current.active_feature = Some(target.clone());
                }
                inputs.state = current;
                let _ = act_tx.send(LiveProgress {
                    activity: Some(
                        "Refreshing planning context after another conversation saved…".into(),
                    ),
                    ..Default::default()
                });
                outcome = run(&inputs, remaining);
            }
            drop(act_tx);
            let _ = forwarder.join();
            let _ = worker_evt_tx.send(TurnEvt::Done(Box::new(outcome)));
        });

        TurnController {
            author_run_id,
            author_session_id,
            specification_chat,
            rx: evt_rx,
            keepalive: Some(evt_tx),
            cancel_flag: cancel,
            worker: Some(worker),
        }
    }

    /// Cooperative cancel: the harness notices between stream events.
    pub fn request_cancel(&self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
    }

    pub fn cancel_requested(&self) -> bool {
        self.cancel_flag.load(Ordering::SeqCst)
    }

    /// Poll for the next event, bounded by `wait` so the UI stays responsive.
    pub fn poll(&self, wait: Duration) -> Option<TurnEvt> {
        self.rx.recv_timeout(wait).ok()
    }
}

pub(super) fn user_replied_human_item_ids(state: &PlannerState, task: Option<&str>) -> Vec<String> {
    let Some(scope) = task else {
        return Vec::new();
    };
    state
        .items
        .iter()
        .find(|item| item.conversation_key() == scope && item.authority == Authority::Human)
        .map(|item| vec![item.id.clone()])
        .unwrap_or_default()
}

impl Drop for TurnController {
    fn drop(&mut self) {
        // Guarantee the harness child dies even if the UI abandoned the turn.
        self.request_cancel();
        if let Some(w) = self.worker.take() {
            let _ = w.thread().id();
            // Detached deliberately: a wedged child must not freeze the UI
            // thread. Process death is guaranteed by the cancel flag plus
            // ChildTask's kill-on-drop guard.
        }
    }
}
