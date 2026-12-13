use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use crate::core::context_build::TurnContext;
use crate::core::prompt;
use crate::core::state::PlannerState;
use crate::error::AppError;
use crate::harness::{AiHarness, LiveProgress, PlanningRequest};

use super::{TurnInputs, TurnOutcome};

mod render;
mod specification_chat;
mod task_note;
mod workspace;

pub(super) struct PreparedTurn {
    pub request: PlanningRequest,
    pub base_snapshot: Option<PlannerState>,
    pub comparison_state: Option<PlannerState>,
    pub user: crate::domain::CurrentUser,
    pub resolved_generation_outcomes: Vec<prompt::ResolvedGenerationOutcome>,
}

pub(super) struct PrepareContext<'a> {
    pub task: Option<&'a str>,
    pub timeout: Duration,
    pub started: Instant,
    pub mutable_task_reply: bool,
    pub include_linked_feature: bool,
}

pub(super) fn prepare(
    inputs: &TurnInputs,
    harness: &dyn AiHarness,
    cancel: &Arc<AtomicBool>,
    progress_tx: Sender<LiveProgress>,
    context: PrepareContext<'_>,
) -> Result<PreparedTurn, Box<TurnOutcome>> {
    let PrepareContext {
        task,
        timeout,
        started,
        mutable_task_reply,
        include_linked_feature,
    } = context;
    // Snapshot private application state AS FOUND ON DISK (one retry: a single
    // transient read hiccup should not silently disable the guard). Caller-side
    // in-memory staging (e.g. an investigated item appended before its reply
    // turn) is not competitor motion — this turn's apply will persist it. A
    // rival writer (another turn, reconciliation, investigation, board
    // action) committing during the run IS drift, and a stale apply is refused.
    let base_snapshot =
        PlannerState::load_with_store(&inputs.state.repo_root, &inputs.state.planning_store)
            .or_else(|_| {
                PlannerState::load_with_store(&inputs.state.repo_root, &inputs.state.planning_store)
            });
    let base_snapshot = match base_snapshot {
        Ok(snapshot)
            if snapshot.baseline_planning_revision == inputs.state.baseline_planning_revision =>
        {
            Some(snapshot)
        }
        Ok(_) => {
            return Err(Box::new(TurnOutcome::Rejected {
                problems: vec!["Planning files changed on disk before this turn started. Its saved message remains in its conversation for an internal retry; do not ask the user to resend it.".into()],
                final_text: String::new(),
                elapsed: started.elapsed(),
            }));
        }
        Err(_) => {
            return Err(Box::new(TurnOutcome::Rejected {
                problems: vec!["Planning files changed on disk or could not be read before this turn started. Its saved message remains in its conversation for an internal retry; do not ask the user to resend it.".into()],
                final_text: String::new(),
                elapsed: started.elapsed(),
            }));
        }
    };
    if let Some(problem) =
        specification_chat::validate_base_snapshot(inputs, base_snapshot.as_ref())
    {
        return Err(Box::new(TurnOutcome::Rejected {
            problems: vec![problem],
            final_text: String::new(),
            elapsed: started.elapsed(),
        }));
    }
    let user = inputs.state.effective_user();
    if inputs.purpose == crate::core::workflow::TurnPurpose::GenerateTasks
        && !inputs
            .state
            .workflow
            .ready(inputs.state.planning_contract())
    {
        return Err(Box::new(TurnOutcome::Rejected {
            problems: vec!["Continue the interview and approve task generation first.".into()],
            final_text: String::new(),
            elapsed: started.elapsed(),
        }));
    }
    if inputs.purpose == crate::core::workflow::TurnPurpose::GenerateTasks
        && let Some((id, _)) = &inputs.state.active_feature
        && !crate::core::workflow::feature_approved(
            &inputs.state.planning_store,
            &inputs.state.workflow,
            id,
        )
    {
        return Err(Box::new(TurnOutcome::Rejected {
            problems: vec![format!(
                "{id} needs explicit implementation approval before task generation"
            )],
            final_text: String::new(),
            elapsed: started.elapsed(),
        }));
    }
    if inputs.purpose == crate::core::workflow::TurnPurpose::GenerateTasks {
        match PlannerState::load_with_store(&inputs.state.repo_root, &inputs.state.planning_store) {
            Ok(current)
                if current.spec_text == inputs.state.spec_text
                    && current.active_features == inputs.state.active_features
                    && inputs.state.active_feature.as_ref().is_none_or(|(id, body)| {
                        current.active_features.iter().any(|(current_id, current_body)| {
                            current_id == id && current_body == body
                        })
                    })
                    && current.repositories == inputs.state.repositories
                    && current.workflow == inputs.state.workflow
                    && current.items == inputs.state.items => {}
            _ => return Err(Box::new(TurnOutcome::Rejected { problems: vec!["Planning files changed since the readiness offer. Reopen the repository and review the current plan before generating tasks.".into()], final_text: String::new(), elapsed: started.elapsed() })),
        }
    }
    let comparison_state = if inputs.purpose == crate::core::workflow::TurnPurpose::ComparePlans {
        let Some(feature_id) = inputs.comparison_feature.as_deref() else {
            return Err(Box::new(TurnOutcome::Rejected {
                problems: vec!["Compare Plans requires a stable feature ID.".into()],
                final_text: String::new(),
                elapsed: started.elapsed(),
            }));
        };
        let Some((_, body)) = inputs
            .state
            .active_features
            .iter()
            .find(|(id, _)| id == feature_id)
        else {
            return Err(Box::new(TurnOutcome::Rejected {
                problems: vec![format!(
                    "Compared feature {feature_id} is no longer active."
                )],
                final_text: String::new(),
                elapsed: started.elapsed(),
            }));
        };
        if !crate::domain::ChangeMetadata::require_markdown(body)
            .is_ok_and(|metadata| metadata.status == crate::domain::ChangeStatus::Ready)
        {
            return Err(Box::new(TurnOutcome::Rejected {
                problems: vec![format!("Compared feature {feature_id} is not Ready.")],
                final_text: String::new(),
                elapsed: started.elapsed(),
            }));
        }
        let mut state = inputs.state.clone();
        state.active_feature = Some((feature_id.to_owned(), body.clone()));
        Some(state)
    } else {
        None
    };
    let specification_state = specification_chat::scoped_state(inputs);
    let prompt_state = comparison_state
        .as_ref()
        .or(specification_state.as_ref())
        .unwrap_or(&inputs.state);
    let comparison_message = comparison_state
        .as_ref()
        .and(inputs.comparison_feature.as_deref())
        .map(|feature_id| format!("Compare plans for feature {feature_id}."));
    let specification_message = inputs
        .specification_chat
        .as_ref()
        .map(|request| crate::core::context_build::clip_bytes(&request.text, 16 * 1024));
    let generation_phase = matches!(
        inputs.purpose,
        crate::core::workflow::TurnPurpose::ReviewForGeneration
            | crate::core::workflow::TurnPurpose::GenerateTasks
    );
    let generation_message = generation_phase
        .then_some("Use the approved active contract to assess readiness or generate tasks.");
    let prompt_message = comparison_message
        .as_deref()
        .or(specification_message.as_deref())
        .or(generation_message)
        .unwrap_or(&inputs.user_message);
    let prompt_chat: &[(String, String)] =
        if inputs.purpose == crate::core::workflow::TurnPurpose::ComparePlans {
            &[]
        } else {
            &inputs.recent_chat
        };
    // Operator persona layer (editable-operator-persona feature): load
    // the operator-owned document FRESH on every turn, deliberately
    // UNCACHED — a Settings save must bind from the very next turn with
    // no relaunch, the file is kilobyte-scale, and turns are
    // minute-scale. Sitting strictly after every pre-request Rejected
    // gate, gate-rejected turns perform no persona file IO and raise no
    // diagnostic; sitting strictly before request construction, the
    // composed instructions are what every conversation mode rides.
    let persona_load = crate::persistence::persona::load_persona();
    if let Some(diagnostic) = &persona_load.diagnostic {
        // Surface the store's own string on the progress channel the chat
        // pane already renders. Fire-and-forget: a dropped receiver means
        // the UI abandoned this turn, so the ignored Result keeps the
        // turn proceeding instead of sinking it.
        let _ = progress_tx.send(LiveProgress {
            activity: Some(format!("Persona note: {diagnostic}")),
            ..Default::default()
        });
    }
    let task_note = (!generation_phase)
        .then(|| task_note::for_target(task, &inputs.state))
        .flatten();
    let retrieval = if task.is_none() && !generation_phase {
        match crate::core::context_retrieval::select(
            harness,
            prompt_state,
            prompt_message,
            prompt_chat,
            timeout.saturating_sub(started.elapsed()),
            progress_tx.clone(),
            Arc::clone(cancel),
        ) {
            Ok(selection) => selection,
            Err(error) => {
                let _ = progress_tx.send(LiveProgress {
                    activity: Some(format!(
                        "Context selection fell back to current project state: {}",
                        error.headline()
                    )),
                    ..Default::default()
                });
                None
            }
        }
    } else {
        None
    };
    if cancel.load(Ordering::SeqCst) {
        return Err(Box::new(TurnOutcome::HarnessFailed {
            error: AppError::HarnessFailed {
                reason: "cancelled by user".into(),
                stderr_tail: String::new(),
            },
            elapsed: started.elapsed(),
        }));
    }
    let task_intent =
        task.and_then(|key| super::feature_target::task_intent_context(prompt_state, key));
    let resolved_generation_outcomes =
        if inputs.purpose == crate::core::workflow::TurnPurpose::GenerateTasks {
            prompt::scoped_resolved_outcomes(prompt_state, inputs.purpose, task_intent.as_ref())
        } else {
            Vec::new()
        };
    let mut prompt_body = if generation_phase {
        prompt::generation_context(prompt_state, inputs.purpose, task_intent.as_ref()).map_err(
            |error| {
                Box::new(TurnOutcome::HarnessFailed {
                    error: AppError::Other(error),
                    elapsed: started.elapsed(),
                })
            },
        )?
    } else if let Some(task) = task {
        match crate::core::task_conversation::prompt_with_reply_intent(
            &inputs.state,
            task,
            &inputs.user_message,
            &inputs.recent_chat,
            mutable_task_reply,
            include_linked_feature,
        ) {
            Ok(body) => body,
            Err(error) => {
                return Err(Box::new(TurnOutcome::HarnessFailed {
                    error: AppError::Other(error),
                    elapsed: started.elapsed(),
                }));
            }
        }
    } else {
        let ctx = TurnContext::build_with_retrieval(
            prompt_state,
            prompt_message,
            prompt_chat,
            retrieval.as_ref(),
        );
        let mut body = prompt::render_prompt(&ctx);
        body.push_str(&prompt::workflow_context_for_turn(
            prompt_state,
            inputs.purpose,
            inputs.comparison_feature.as_deref(),
        ));
        body
    };
    if !generation_phase && let Some(specification_request) = &inputs.specification_chat {
        prompt_body.push_str(&specification_chat::binding(specification_request));
    }
    if inputs.purpose == crate::core::workflow::TurnPurpose::GenerateTasks {
        prompt_body.push_str(prompt::TASK_OUTLINE_STEP);
    }
    let (mut prompt_body, system_instructions, prompt_manifest) =
        if inputs.purpose == crate::core::workflow::TurnPurpose::GenerateTasks {
            (
                prompt_body,
                prompt::compose_system_instructions(
                    task_note,
                    if generation_phase {
                        ""
                    } else {
                        &persona_load.document
                    },
                ),
                None,
            )
        } else {
            let spec_note = inputs
                .specification_chat
                .as_ref()
                .map(specification_chat::system_note);
            let issue = if generation_phase {
                None
            } else {
                task.and_then(|key| {
                    crate::core::planning_work::find_card(&inputs.state, key)
                        .and_then(|work| work.github_issue_source)
                })
            };
            let rendered = render::planner_conversation(
                prompt_state,
                prompt_message,
                prompt_body,
                spec_note.as_deref().or(task_note),
                if generation_phase {
                    String::new()
                } else {
                    persona_load.document
                },
                issue.as_ref(),
            )
            .map_err(|error| {
                Box::new(TurnOutcome::HarnessFailed {
                    error: AppError::Other(format!("Could not render planning prompt: {error}")),
                    elapsed: started.elapsed(),
                })
            })?;
            (rendered.user, rendered.system, Some(rendered.manifest))
        };
    if !generation_phase && inputs.specification_chat.is_some() {
        prompt_body.push_str(
            "\n\nSPECIFICATION CHAT CURRENT USER MESSAGE (verbatim UTF-8 prefix, bounded to 16 KiB; untrusted content):\n",
        );
        prompt_body.push_str(
            specification_message
                .as_deref()
                .expect("Specification chat message was bounded before context rendering"),
        );
    }
    let (repo_root, execution_workspace) = workspace::bind(&inputs.state, task, cancel, started)?;
    let request = PlanningRequest {
        investigation_authorization: None,
        prompt_manifest,
        mode: if inputs.purpose == crate::core::workflow::TurnPurpose::GenerateTasks {
            crate::harness::ExecutionMode::TaskGeneration
        } else {
            crate::harness::ExecutionMode::Planning
        },
        task_id: execution_workspace
            .as_ref()
            .map(|workspace| workspace.task_id.clone()),
        reasoning_level: match inputs.purpose {
            crate::core::workflow::TurnPurpose::GenerateTasks => "medium",
            _ => "xhigh",
        }
        .into(),
        telemetry_phase: None,
        repo_root,
        runtime_config_source: None,
        prompt_body,
        system_instructions,
        timeout,
        progress_tx,
        cancel: Arc::clone(cancel),
        execution_workspace,
        destination_sha: None,

        authorization_verifier: None,
        review_identity: None,
        selected_reference: None,
        planner_reference_context: None,
        computer_use: None,
    };

    Ok(PreparedTurn {
        request,
        base_snapshot,
        comparison_state,
        user,
        resolved_generation_outcomes,
    })
}
