use crate::domain::{ChatMessage, ChatRole};

pub(super) fn finish(
    project: &mut crate::app::session::Project,
    result: Result<crate::app::manager::ManagerOutput, String>,
) -> bool {
    let recovery_replay = project.activity.manager_recovery_replay;
    let mut defer_pending_dispatch = recovery_replay;
    project.activity.manager_recovery_replay = false;
    let (run_saved, source_events, completed_event, failed_event) = project
        .activity
        .manager
        .as_ref()
        .map(|manager| {
            (
                manager.run_event_saved(),
                manager.source_events().to_vec(),
                manager.run_event(crate::domain::ManagerRunOutcomeV1::Completed, 2),
                manager.run_event(crate::domain::ManagerRunOutcomeV1::Failed, 2),
            )
        })
        .unwrap_or_default();
    let baseline_review_id = project
        .activity
        .manager
        .as_ref()
        .and_then(crate::app::manager::Manager::baseline_review_id)
        .map(str::to_owned);
    project.activity.manager = None;
    project.activity.manager_progress = Default::default();
    match result {
        Ok(output) => {
            project.activity.last_manager_error = None;
            let dispositions = crate::app::manager::persist_dispositions(
                project,
                &output.proposed_actions,
                &output.evidence_hashes,
                &output.planning_revision,
                &output.code_review_targets,
            );
            let mut text = crate::app::manager::persist_output(project, &output);
            match dispositions {
                Ok(messages) if !messages.is_empty() => {
                    text.push_str("\n\n");
                    text.push_str(&messages.join("\n"));
                }
                Err(error) => text.push_str(&format!(
                    "\n\nManager decisions could not be saved to the Board: {error}"
                )),
                _ => {}
            }
            let mut message = ChatMessage::new(ChatRole::Agent, text, None);
            message.verified_repository_evidence = output.verified_repository_evidence;
            message.baseline_review_id = output.baseline_review_id;
            if run_saved {
                if let Some(event) = completed_event {
                    if let Err(error) = project.remember_manager_run_message(message.clone(), event)
                    {
                        project.activity.manager_history_error = Some(format!(
                            "Manager output was applied but its durable completion event could not be saved: {error}"
                        ));
                        if !recovery_replay {
                            retain_source_events(project, &source_events);
                        }
                        project.activity.manager_history.push(message);
                        project.activity.manager_history =
                            crate::persistence::manager_activity::retain_recent_and_pending(
                                std::mem::take(&mut project.activity.manager_history),
                            );
                    }
                } else {
                    project.remember_manager_activity(message);
                }
            } else {
                project.remember_manager_activity(message);
            }
        }
        Err(error) => {
            let detail =
                crate::core::context_build::clip(&crate::error::redact_secrets(&error), 1200);
            let mut persistence_error = None;
            if run_saved && let Some(event) = failed_event {
                let checkpoint_hash = event.checkpoint_sha256.clone();
                let attempts = crate::domain::chatlog::checkpoint_attempts(
                    &crate::persistence::manager_activity::load(&project.chat_slug),
                    &checkpoint_hash,
                );
                let failed_saved = project
                    .persist_manager_run_event(event.clone(), "Manager check failed.")
                    .is_ok();
                if failed_saved && attempts < 2 {
                    let mut retry = event;
                    retry.sequence = 3;
                    retry.outcome = crate::domain::ManagerRunOutcomeV1::Retried;
                    retry.checkpoint = None;
                    let retry_saved = project
                        .persist_manager_run_event(
                            retry,
                            "Manager will retry this saved event batch once.",
                        )
                        .is_ok();
                    if retry_saved {
                        defer_pending_dispatch = true;
                    } else {
                        persistence_error = Some("Manager retry marker could not be saved; its source events were retained in the queue for review.".into());
                        retain_source_events(project, &source_events);
                    }
                }
                if !failed_saved {
                    persistence_error = Some("Manager failure event could not be saved; its source events were retained in the queue for review.".into());
                    retain_source_events(project, &source_events);
                }
            } else {
                retain_source_events(project, &source_events);
            }
            let changed = project.activity.last_manager_error.as_deref() != Some(&detail);
            project.activity.last_manager_error = Some(detail.clone());
            if changed || baseline_review_id.is_some() {
                let mut message = ChatMessage::new(
                    ChatRole::System,
                    format!("Manager check unavailable: {detail}"),
                    None,
                );
                message.baseline_review_id = baseline_review_id;
                project.remember_manager_activity(message);
            }
            if let Some(error) = persistence_error {
                project.activity.manager_history_error = Some(error);
            }
        }
    }
    defer_pending_dispatch
}

fn retain_source_events(project: &mut crate::app::session::Project, source_events: &[String]) {
    project
        .activity
        .pending
        .extend(source_events.iter().cloned());
}
