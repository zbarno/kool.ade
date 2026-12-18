use super::*;

impl KooladeApp {
    pub(super) fn poll_implementations(&mut self) {
        if let Screen::Connected(project) = &mut self.screen {
            let mut finished = Vec::new();
            let mut claim_errors = std::collections::BTreeMap::new();
            let mut remote_settled = std::collections::BTreeSet::new();
            let mut checklist_dirty = Vec::new();
            let mut verified_checkpoint = false;
            for (ticket, ctrl) in &project.active_implementations {
                for _ in 0..64 {
                    match ctrl.poll() {
                        Some(crate::core::implementation::Event::Progress(p)) => {
                            // The verified snapshot is persisted immediately before the
                            // independent reviewer starts. Refresh it at that boundary so
                            // self-improvement can advance while review is still running.
                            verified_checkpoint |= p.activity.as_deref()
                                == Some(
                                    "Running independent read-only CodeReviewer on the frozen task diff…",
                                );
                            project.activity.ensure_overall();
                            if let Some(overall) = project.activity.overall.as_mut() {
                                overall.update(Default::default());
                            }
                            let checklist_changed = {
                                let activity =
                                    project.activity.tasks.entry(ticket.clone()).or_default();
                                let revision = activity.checklist_revision;
                                let new_dependency_requests = p
                                    .dependency_requests
                                    .iter()
                                    .filter(|request| {
                                        !activity
                                            .dependency_requests
                                            .iter()
                                            .any(|known| known.id == request.id)
                                    })
                                    .cloned()
                                    .collect::<Vec<_>>();
                                activity.update(*p);
                                for request in new_dependency_requests {
                                    if request.status
                                        != crate::harness::DependencyRequestStatus::Failed
                                    {
                                        project
                                            .activity
                                            .pending_dependency_reviews
                                            .push((ticket.clone(), request));
                                    }
                                }
                                activity.checklist_revision != revision
                            };
                            project.activity.mark_ticket_dirty(ticket);
                            if checklist_changed {
                                checklist_dirty.push(ticket.clone());
                            }
                        }
                        Some(crate::core::implementation::Event::Done(result)) => {
                            finished.push((ticket.clone(), *result));
                            break;
                        }
                        Some(crate::core::implementation::Event::ClaimBlocked(error)) => {
                            let failure = crate::core::implementation::Failure::new(
                                crate::core::implementation::FailureKind::Other,
                                crate::core::implementation::RecoveryDisposition::UserAction,
                                error.to_string(),
                            );
                            claim_errors.insert(ticket.clone(), error);
                            finished.push((ticket.clone(), Err(failure)));
                            break;
                        }
                        Some(crate::core::implementation::Event::RemoteSettled) => {
                            remote_settled.insert(ticket.clone());
                            finished.push((
                                ticket.clone(),
                                Err(crate::core::implementation::Failure::new(
                                    crate::core::implementation::FailureKind::Other,
                                    crate::core::implementation::RecoveryDisposition::ExplicitResume,
                                    "Authenticated pre-command failure was settled. Resume implementation to start a fresh reviewed attempt.",
                                )),
                            ));
                            break;
                        }
                        Some(crate::core::implementation::Event::ClaimWarning(warning)) => {
                            project.queue.last_error = warning.clone();
                            project.activity.pending.push(warning);
                        }
                        None => break,
                    }
                }
            }
            if verified_checkpoint {
                project.refresh_implementations();
            }
            for ticket in checklist_dirty {
                project.save_task_activity(&ticket);
            }
            for (ticket, result) in finished {
                let cancellation_requested = project.task_cancelled(&ticket);
                let pause_requested = project.queue.task_paused(&ticket);
                if let Some(task_id) = project
                    .task_documents
                    .iter()
                    .find(|document| document.path == ticket)
                    .and_then(|document| document.metadata.as_ref())
                    .map(|metadata| metadata.uid.as_str())
                {
                    crate::persistence::remote_execution_telemetry::clear_task_queue_wait(task_id);
                }
                project.active_implementations.remove(&ticket);
                project.queue.in_flight.remove(&ticket);
                if project.queue.current_ticket.as_ref() == Some(&ticket) {
                    project.queue.current_ticket = None;
                }
                {
                    if let Some(progress) = project.activity.tasks.get_mut(&ticket) {
                        progress.telemetry.finished_ms =
                            Some(chrono::Utc::now().timestamp_millis());
                        progress.activity = Some(match &result {
                            Ok(record) => record.status.label().to_owned(),
                            Err(_) => "Needs attention".into(),
                        });
                        let status = progress.activity.clone().unwrap_or_default();
                        progress.append_activity_status("run", "finished", &status);
                    }
                    project.save_task_activity(&ticket);
                    project.activity.dirty_tickets.remove(&ticket);
                }
                project.refresh_implementations();
                project.last_pr_refresh = None;
                let fresh_blocking_repair_review = result.is_err()
                    && project
                        .implementation_states
                        .get(&ticket)
                        .and_then(|state| state.manager_repair_context.as_ref())
                        .and_then(|context| {
                            crate::core::implementation::manager_findings_for_task(
                                &project.state.planning_store.root,
                                &ticket,
                                &context.task_uid,
                            )
                            .ok()
                            .flatten()
                            .filter(|review| {
                                !review.pass && review.head_sha != context.reviewed_head_sha
                            })
                        })
                        .is_some();
                if fresh_blocking_repair_review {
                    crate::app::manager::finish_code_review_repair(project, &ticket);
                }
                let cleanup_note = result
                    .as_ref()
                    .ok()
                    .and_then(|record| record.cleanup.error.clone());
                let mut text = match result {
                    Ok(record) => {
                        project
                            .implementation_states
                            .insert(ticket.clone(), record.clone());
                        if pause_requested {
                            project.queue.blocked.remove(&ticket);
                            project.queue.recovery_attempts.remove(&ticket);
                        }
                        crate::app::manager::finish_code_review_repair(project, &ticket);
                        let task_event = match record.status {
                            ImplementationStatus::AwaitingApproval => Some(
                                "Implementation complete. Work is verified and saved locally; approval is required before creating a pull request.".to_owned(),
                            ),
                            ImplementationStatus::AwaitingReview => record.pr_url.as_ref().map(|url| {
                                format!("Pull request created for the verified implementation: {url}")
                            }),
                            _ => None,
                        };
                        if let Some(event) = task_event {
                            project.bind_task_conversation_identities();
                            project.task_chats.ensure_loaded(&project.chat_slug);
                            project.task_chats.remember_response(
                                &project.chat_slug,
                                &ticket,
                                vec![ChatMessage::new(
                                    ChatRole::System,
                                    event,
                                    Some(ticket.clone()),
                                )],
                            );
                        }
                        if crate::core::implementation::permits_evidence_only_completion(
                            &record.ticket_text,
                        ) {
                            format!(
                                "Evidence-only task verified against {} at {}. {}",
                                record.base,
                                record.merged_commit.unwrap_or_default(),
                                if project.queue.running {
                                    "Continuing the Auto queue."
                                } else {
                                    "Queue paused."
                                }
                            )
                        } else if record.auto_merge {
                            format!(
                                "Task merged into {} at {}. {}",
                                record.base,
                                record.merged_commit.unwrap_or_default(),
                                if project.queue.running {
                                    "Continuing the Auto queue."
                                } else {
                                    "Queue paused."
                                }
                            )
                        } else if matches!(
                            record.status,
                            ImplementationStatus::ReadyToPublish
                                | ImplementationStatus::AwaitingApproval
                        ) {
                            "Implementation verified and saved locally. PR approval is required before anything is shared.".into()
                        } else {
                            format!(
                                "Implementation verified. Pull request: {}",
                                record.pr_url.unwrap_or_default()
                            )
                        }
                    }
                    Err(error) => {
                        if remote_settled.remove(&ticket) {
                            project.queue.blocked.insert(ticket.clone(), error.clone());
                            project.queue.last_error = error.message.clone();
                            "Authenticated pre-command failure was settled. Resume implementation to start a fresh reviewed attempt.".into()
                        } else if fresh_blocking_repair_review {
                            project.queue.blocked.remove(&ticket);
                            project.queue.recovery_attempts.remove(&ticket);
                            "Fresh independent review found blocking findings. The current repair batch was reconciled and requires Manager attention.".into()
                        } else if cancellation_requested {
                            crate::app::manager::mark_code_review_repair_failed(
                                project,
                                &ticket,
                                "cancellation was requested",
                            );
                            project.queue.blocked.remove(&ticket);
                            project.queue.recovery_attempts.remove(&ticket);
                            "Cancellation requested. Preserved implementation files and history; this task will not restart automatically.".into()
                        } else if pause_requested {
                            project.queue.recovery_attempts.remove(&ticket);
                            "Task paused. Preserved implementation files and history; resume this task when you are ready.".into()
                        } else if let Some(claim_error) = claim_errors.remove(&ticket) {
                            crate::app::manager::mark_code_review_repair_failed(
                                project,
                                &ticket,
                                &claim_error.to_string(),
                            );
                            project.queue.blocked.insert(ticket.clone(), error.clone());
                            project.queue.last_error = claim_error.to_string();
                            format!("Implementation did not start: {}", claim_error)
                        } else {
                            project.bind_task_conversation_identities();
                            project.task_chats.ensure_loaded(&project.chat_slug);
                            project.task_chats.remember_response(
                                &project.chat_slug,
                                &ticket,
                                vec![ChatMessage::new(
                                    ChatRole::System,
                                    format!("Implementation or pull request creation failed and needs attention: {}", error.message),
                                    Some(ticket.clone()),
                                )],
                            );
                            project.queue.blocked.insert(ticket.clone(), error.clone());
                            project.queue.last_error =
                                match crate::core::implementation::record_failed_attempt(
                                    &project.state.planning_store.root,
                                    &ticket,
                                    &error.message,
                                    error.resume_context.as_deref(),
                                ) {
                                    Ok(Some(record)) => {
                                        project
                                            .implementation_states
                                            .insert(ticket.clone(), record);
                                        error.message.clone()
                                    }
                                    Ok(None) => error.message.clone(),
                                    Err(persist_error) => format!(
                                        "{}\nCould not persist the blocked retry state: {persist_error:#}",
                                        error.message
                                    ),
                                };
                            if project
                                .queue
                                .recoverable_tickets(&project.task_documents)
                                .contains(&ticket)
                            {
                                "Recoverable orchestration failure; automatically resuming preserved task work.".into()
                            } else {
                                crate::app::manager::mark_code_review_repair_failed(
                                    project,
                                    &ticket,
                                    &error.message,
                                );
                                format!(
                                    "The task needs attention after automatic recovery. Its work is preserved. Failure: {}",
                                    error.message
                                )
                            }
                        }
                    }
                };
                if let Some(error) = cleanup_note {
                    text.push_str(&format!("\nTask completed, but task repository cleanup needs attention: {error}. Cleanup will retry automatically."));
                }
                if project.queue_lock.is_some()
                    && let Err(error) = project.queue.save(&project.state.planning_store.root)
                {
                    project.queue.running = false;
                    project.queue.last_error.push_str(&format!("\nCannot save queue: {error}. Check disk space and permissions; this failure may not survive a restart."));
                }
                if !project.queue.running && project.active_implementations.is_empty() {
                    project.queue_lock = None;
                }
                project.activity.pending.push(text.clone());
                project.remember_chat(vec![ChatMessage::new(ChatRole::System, text, None)]);
                project.refresh_git();
            }
        }
    }
}
