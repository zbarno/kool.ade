mod decode;
mod feature_target;
mod generation;
mod request;
mod revision_guard;
mod specification_chat;
mod task_reply_guard;
#[cfg(test)]
pub(super) use decode::decode_envelope;
pub(super) use decode::{EnvelopeDecode, decode_catalogued_envelope};

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use crate::core::apply::apply_with_author;
use crate::core::state::PlannerState;
use crate::core::validation::{self};
use crate::error::AppError;
use crate::harness::{AiHarness, LiveProgress};

use super::{TurnInputs, TurnOutcome};

#[derive(Clone, Copy)]
pub(super) struct TaskReplyGuard<'a> {
    pub(super) chat_slug: &'a str,
    pub(super) task_key: &'a str,
    pub(super) message_id: &'a str,
    pub(super) claim_id: Option<&'a str>,
    pub(super) expected_feature_uid: Option<&'a str>,
}

pub(super) struct RunOptions<'a> {
    pub(super) author: Option<(&'a str, &'a str)>,
    pub(super) task: Option<&'a str>,
    pub(super) task_reply_guard: Option<TaskReplyGuard<'a>>,
    pub(super) timeout: Duration,
    pub(super) read_only: bool,
}

pub(super) fn task_feature_uid(state: &PlannerState, task: &str) -> Option<String> {
    feature_target::task_feature_uid(state, task)
}

#[cfg(test)]
pub(super) fn run_turn(
    inputs: &TurnInputs,
    harness: &dyn AiHarness,
    cancel: &Arc<AtomicBool>,
    progress_tx: Sender<LiveProgress>,
    task: Option<&str>,
    task_reply_guard: Option<TaskReplyGuard<'_>>,
    timeout: Duration,
) -> TurnOutcome {
    run_turn_mode(
        inputs,
        harness,
        cancel,
        progress_tx,
        RunOptions {
            author: None,
            task,
            task_reply_guard,
            timeout,
            read_only: false,
        },
    )
}

#[cfg(test)]
pub(super) fn run_turn_read_only(
    inputs: &TurnInputs,
    harness: &dyn AiHarness,
    cancel: &Arc<AtomicBool>,
    progress_tx: Sender<LiveProgress>,
    task: Option<&str>,
    task_reply_guard: Option<TaskReplyGuard<'_>>,
    timeout: Duration,
) -> TurnOutcome {
    run_turn_mode(
        inputs,
        harness,
        cancel,
        progress_tx,
        RunOptions {
            author: None,
            task,
            task_reply_guard,
            timeout,
            read_only: true,
        },
    )
}

pub(super) fn run_turn_mode(
    inputs: &TurnInputs,
    harness: &dyn AiHarness,
    cancel: &Arc<AtomicBool>,
    progress_tx: Sender<LiveProgress>,
    options: RunOptions<'_>,
) -> TurnOutcome {
    let RunOptions {
        author,
        task,
        task_reply_guard,
        timeout,
        read_only,
    } = options;
    let started = Instant::now();
    if !specification_chat::mode_matches(inputs, read_only) {
        return specification_chat::rejected(
            "Specification conversation mode did not match its captured user choice.".into(),
            String::new(),
            started.elapsed(),
        );
    }
    let expected_feature_uid = task_reply_guard.and_then(|guard| guard.expected_feature_uid);
    if let Err(problem) =
        feature_target::validate_task_link(&inputs.state, task, expected_feature_uid)
    {
        return TurnOutcome::Rejected {
            problems: vec![problem],
            final_text: String::new(),
            elapsed: started.elapsed(),
        };
    }
    let prepared = match request::prepare(
        inputs,
        harness,
        cancel,
        progress_tx,
        request::PrepareContext {
            task,
            timeout,
            started,
            mutable_task_reply: task_reply_guard.is_some(),
            include_linked_feature: !read_only,
        },
    ) {
        Ok(prepared) => prepared,
        Err(outcome) => return *outcome,
    };
    let base_snapshot = prepared.base_snapshot;
    let user = prepared.user;
    let resolved_generation_outcomes = prepared.resolved_generation_outcomes;
    let request = prepared.request;
    let result = generation::execute(
        inputs.purpose == crate::core::workflow::TurnPurpose::GenerateTasks,
        harness,
        &request,
        &inputs.state,
        started,
        &resolved_generation_outcomes,
    );
    let (outcome, generation_revision) = match result {
        Ok(outcome) => outcome,
        Err(error) => {
            return TurnOutcome::HarnessFailed {
                error,
                elapsed: started.elapsed(),
            };
        }
    };
    if cancel.load(Ordering::SeqCst) {
        return TurnOutcome::HarnessFailed {
            error: AppError::HarnessFailed {
                reason: "cancelled by user".into(),
                stderr_tail: String::new(),
            },
            elapsed: started.elapsed(),
        };
    }
    if read_only {
        if let Some(problem) = specification_chat::stale_target_problem(inputs) {
            return specification_chat::rejected(problem, outcome.final_text, started.elapsed());
        }
        return TurnOutcome::Discussion {
            final_text: specification_chat::discussion_text(
                inputs,
                outcome.final_text,
                request.prompt_manifest.as_ref(),
            ),
            clarification: read_only,
            elapsed: started.elapsed(),
        };
    }
    // Decode (or discover the absence of) the structured block.
    match decode_catalogued_envelope(
        &outcome.final_text,
        inputs.purpose,
        request.prompt_manifest.as_ref(),
    ) {
        EnvelopeDecode::Env(env) => {
            if task.is_some_and(|key| {
                crate::core::task_conversation::is_opportunity_conversation_key(key)
            }) && crate::core::task_conversation::opportunity_discussion_requests_project_change(&env)
            {
                return TurnOutcome::Rejected {
                    problems: vec!["Improvement proposal discussions cannot change planning state or create project actions. Use the proposal's explicit Task Details controls for decisions.".into()],
                    final_text: outcome.final_text,
                    elapsed: started.elapsed(),
                };
            }
            if inputs.purpose == crate::core::workflow::TurnPurpose::Question
                && (env.updated_specification.is_some()
                    || env.document_updates.as_ref().is_some_and(|items| !items.is_empty())
                    || env.interview.is_some()
                    || env.task_stories.is_some()
                    || env.planning_tasks.as_ref().is_some_and(|items| !items.is_empty())
                    || env.task_outline.is_some()
                    || env.requested_action.is_some()
                    || env.plans.is_some()
                    || env.recommendation.is_some())
            {
                return TurnOutcome::Rejected {
                    problems: vec!["Question tasks cannot create or update specifications, task stories, or project actions. Answer the question directly; raise only a related unresolved board item when needed.".into()],
                    final_text: outcome.final_text,
                    elapsed: started.elapsed(),
                };
            }
            let documentation_refresh = task
                .and_then(|key| crate::core::planning_work::find(&inputs.state, key))
                .is_some_and(|work| {
                    work.kind == crate::core::planning_work::WorkKind::DocumentationRefresh
                });
            if env
                .planning_tasks
                .as_ref()
                .is_some_and(|items| !items.is_empty())
                && !documentation_refresh
            {
                return TurnOutcome::Rejected {
                    problems: vec![
                        "Only Refresh Documentation tasks can create discovery tasks.".into(),
                    ],
                    final_text: outcome.final_text,
                    elapsed: started.elapsed(),
                };
            }
            if let Some(task) = task {
                let item_id = inputs.state.items.iter().find(|item| item.conversation_key() == task)
                    .map(|item| item.id.as_str()).unwrap_or(task);
                let work = crate::core::planning_work::find(&inputs.state, task);
                let feature_planning = task.starts_with("planning:")
                    || task.starts_with("feature:")
                    || work.as_ref().is_some_and(|work| work.kind != crate::core::planning_work::WorkKind::Question);
                let authorized_task_generation = inputs.purpose
                    == crate::core::workflow::TurnPurpose::GenerateTasks
                    && work.as_ref().is_some_and(|work| {
                        work.kind == crate::core::planning_work::WorkKind::TaskGeneration
                            && work.task_intent_uid.is_some()
                            && work.feature_uid.is_some()
                    });
                if env.requested_action.is_some()
                    || (!feature_planning && env.interview.is_some())
                    || (env.task_stories.is_some() && !authorized_task_generation)
                    || (env.task_outline.is_some() && !authorized_task_generation)
                    || (!feature_planning && env.next_question_id.as_deref().is_some_and(|id| id != item_id)) {
                    return TurnOutcome::Rejected {
                        problems: vec!["Task conversations cannot advance the project interview, generate tasks, or redirect the conversation to another item; they also cannot run project-level actions.".into()],
                        final_text: outcome.final_text, elapsed: started.elapsed(),
                    };
                }
            }
            // Validate against the PRE-mutation snapshot.
            let user_replied_item_ids =
                super::controller::user_replied_human_item_ids(&inputs.state, task);
            let validate = if inputs.specification_chat.is_some() {
                validation::validate_specification_proposal
            } else {
                validation::validate_for_turn_with_user_message
            };
            match validate(
                &env,
                prepared.comparison_state.as_ref().unwrap_or(&inputs.state),
                &user,
                inputs.purpose,
                &user_replied_item_ids,
                &inputs.user_message,
            ) {
                Err(problems) => TurnOutcome::Rejected {
                    problems,
                    final_text: outcome.final_text,
                    elapsed: started.elapsed(),
                },
                Ok(mut normalized) => {
                    if let Err(problem) =
                        specification_chat::validate_proposal(inputs, &mut normalized)
                    {
                        return specification_chat::rejected(
                            problem,
                            outcome.final_text,
                            started.elapsed(),
                        );
                    }
                    normalized.task_intent_context =
                        task.and_then(|key| feature_target::task_intent_context(&inputs.state, key));
                    if let Err(problem) =
                        feature_target::validate_updates(
                            &inputs.state,
                            task,
                            expected_feature_uid,
                            &normalized,
                        )
                    {
                        return TurnOutcome::Rejected {
                            problems: vec![problem],
                            final_text: outcome.final_text,
                            elapsed: started.elapsed(),
                        };
                    }
                    let task_reply_lock = if let Some(reply_guard) = task_reply_guard {
                        match task_reply_guard::lock_latest_reply(
                            reply_guard.chat_slug,
                            reply_guard.task_key,
                            reply_guard.message_id,
                            reply_guard.claim_id,
                            &outcome.final_text,
                            started.elapsed(),
                        ) {
                            Ok(lock) => Some(lock),
                            Err(rejected) => return *rejected,
                        }
                    } else {
                        None
                    };
                    // Serialize with every other planning writer, then refuse
                    // to apply this snapshot if the project moved on disk in
                    // the meantime (concurrent turn, reconciliation,
                    // investigation, or board action). A stale apply would
                    // clobber the rival's newer commit; resending is cheaper.
                    let guard = crate::core::writer_gate::acquire();
                    if let Some(problem) = specification_chat::stale_target_problem(inputs) {
                        return specification_chat::rejected(
                            problem,
                            outcome.final_text,
                            started.elapsed(),
                        );
                    }
                    if !revision_guard::unchanged(
                        &inputs.state,
                        base_snapshot.as_ref(),
                        generation_revision.as_deref(),
                    ) {
                        return revision_guard::rejected(&outcome.final_text, started.elapsed());
                    }
                    let mut state = inputs.state.clone();
                    generation::adopt_revision(&mut state, generation_revision);
                    let receipt = match apply_with_author(&mut state, &normalized, author, inputs.comparison_feature.as_deref()) {
                        Ok(rc) => rc,
                        Err(err) => {
                            if matches!(
                                err.downcast_ref::<crate::artifacts::planning_store::StoreError>(),
                                Some(crate::artifacts::planning_store::StoreError::StaleRevision { .. })
                            ) {
                                return TurnOutcome::Rejected {
                                    problems: vec!["Planning files changed on disk while this turn was being saved. The submitted message remains in its conversation for an internal retry; do not ask the user to resend it.".into()],
                                    final_text: outcome.final_text,
                                    elapsed: started.elapsed(),
                                };
                            }
                            return TurnOutcome::HarnessFailed {
                                error: AppError::Other(format!("artifact write failed: {err:#}")),
                                elapsed: started.elapsed(),
                            }
                        }
                    };
                    let save_result = if receipt.changed_store_paths.is_empty() {
                        Ok(String::new())
                    } else {
                        state
                            .planning_store
                            .revision()
                            .map_err(|error| AppError::Other(error.to_string()))
                    };
                    if let Some(lock) = &task_reply_lock
                        && let Err(error) = lock.mark_applied()
                    {
                        normalized.warnings.push(format!(
                            "Planning changes were applied, but the saved task reply retry completion could not be recorded: {error}."
                        ));
                    }
                    drop(guard);
                    TurnOutcome::Applied {
                        state: Box::new(state),
                        receipt,
                        normalized: Box::new(normalized),
                        save_result,
                        elapsed: started.elapsed(),
                        stderr_tail: outcome.stderr_tail,
                    }
                }
            }
        }
        EnvelopeDecode::Absent => TurnOutcome::Rejected {
            problems: vec!["The planner's final message did not include the required structured JSON block, so NO changes were saved. The submitted answer remains saved for internal recovery; do not submit it again.".into()],
            final_text: outcome.final_text,
            elapsed: started.elapsed(),
        },
        EnvelopeDecode::Malformed(detail) => TurnOutcome::Rejected {
            problems: vec![format!("Structured JSON block is malformed ({detail}); NO changes were saved.")],
            final_text: outcome.final_text,
            elapsed: started.elapsed(),
        },
    }
}
