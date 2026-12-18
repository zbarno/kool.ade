use super::*;

mod capability_refresh;
mod queue_state;

fn explicit_publish_for_start(
    qa_correction: bool,
    lifecycle_pr_publication: bool,
    manual: bool,
    status: Option<crate::core::implementation::ImplementationStatus>,
) -> bool {
    !qa_correction
        && (lifecycle_pr_publication
            || (manual
                && status.is_some_and(|status| {
                    matches!(
                        status,
                        crate::core::implementation::ImplementationStatus::ReadyToPublish
                            | crate::core::implementation::ImplementationStatus::AwaitingApproval
                    )
                })))
}

impl KooladeApp {
    pub(super) fn start_implementation_with_claim_mode(
        &mut self,
        ticket: String,
        options: StartOptions,
    ) {
        let StartOptions {
            manual,
            capabilities,
            lifecycle_pr_publication,
            lifecycle_gate_refresh,
            qa_correction,
        } = options;
        if qa_correction {
            let validation = match &self.screen {
                Screen::Connected(project) => {
                    crate::app::root::qa_correction::validate_dispatch_state(project, &ticket)
                }
                Screen::Welcome => Err("Connect a project before resuming a QA correction.".into()),
            };
            if let Err(error) = validation {
                self.toasts.warning(error);
                return;
            }
        }
        if self.preflight_task_start(&ticket, manual, &capabilities) {
            return;
        }
        let project_id = match &self.screen {
            Screen::Connected(project) => project.state.planning_store.project_id,
            _ => return,
        };
        let computer_use = self.computer_use_run_context(project_id);
        if let Screen::Connected(p) = &mut self.screen {
            if p.task_cancelled(&ticket) {
                return;
            }
            if p.implementation_states.get(&ticket).is_some_and(|state| {
                publication_retry::is_terminal(
                    state.status,
                    state.pr_url.is_some(),
                    lifecycle_pr_publication,
                    lifecycle_gate_refresh,
                )
            }) {
                return;
            }
            if !p
                .task_documents
                .iter()
                .any(|d| d.path == ticket && !d.path.ends_with("/README.md"))
            {
                return;
            }
            if let Some(doc) = p.task_documents.iter().find(|d| d.path == ticket)
                && let Some(id) = doc
                    .text
                    .lines()
                    .find_map(|line| line.strip_prefix("Feature ID: "))
                && !crate::core::workflow::feature_approved(
                    &p.state.planning_store,
                    &p.state.workflow,
                    id,
                )
            {
                p.queue.last_error = format!("{id} needs explicit approval before implementation");
                if manual {
                    self.toasts.warning(p.queue.last_error.clone());
                }
                return;
            }
            let target_repo = match crate::core::implementation::target_repository_with_store(
                &p.state.planning_store,
                &p.state.repo_root,
                &ticket,
            ) {
                Ok(target) => target,
                Err(error) => {
                    let message = target_error::message(&ticket, &error);
                    p.queue.last_error = message.clone();
                    p.queue.blocked.insert(
                        ticket.clone(),
                        crate::core::implementation::Failure::other(message.clone()),
                    );
                    self.toasts.danger(message);
                    return;
                }
            };
            let completed_subtasks = super::completed_subtask_uids(p);
            if let Err(error) =
                crate::core::implementation_queue::ticket_readiness_with_reviewed_dependencies(
                    &p.task_documents,
                    &p.implementation_states,
                    &ticket,
                    &completed_subtasks,
                    &super::reviewed_group_dependencies(p),
                )
            {
                p.queue.last_error = error;
                return;
            }
            let code_repository_id =
                match crate::core::implementation::task_repository_id_with_store(
                    &p.state.planning_store,
                    &ticket,
                ) {
                    Ok(id) => id,
                    Err(error) => {
                        let message = format!("Cannot identify the task code repository: {error}");
                        p.queue.last_error = message.clone();
                        self.toasts.warning(message);
                        return;
                    }
                };
            let self_improvement_task = match self_improvement::authorize_task_start(
                &p.state.planning_store,
                &p.task_documents,
                &ticket,
                &code_repository_id,
            ) {
                Ok(is_self_improvement) => is_self_improvement,
                Err(message) => {
                    p.queue.last_error = message.clone();
                    self.toasts.warning(message);
                    return;
                }
            };
            let claim_request = match claim::prepare(
                p.state.planning_store.project_id,
                &p.task_documents,
                &ticket,
            ) {
                Ok(request) => request,
                Err(error) => {
                    p.queue.last_error = error.to_string();
                    self.toasts.warning(error.to_string());
                    return;
                }
            };
            let running = p
                .active_implementations
                .keys()
                .cloned()
                .collect::<std::collections::BTreeSet<_>>();
            if let Some(reason) = crate::core::implementation_queue::active_scope_conflict(
                &p.task_documents,
                &ticket,
                &running,
            ) {
                p.queue.last_error = reason;
                return;
            }
            let explicit_publish = explicit_publish_for_start(
                qa_correction,
                lifecycle_pr_publication,
                manual,
                p.implementation_states
                    .get(&ticket)
                    .map(|state| state.status),
            );
            let requested_changes = p
                .implementation_states
                .get(&ticket)
                .is_some_and(|state| state.status == ImplementationStatus::ChangesRequested);
            let task_metadata = p
                .task_documents
                .iter()
                .find(|doc| doc.path == ticket)
                .and_then(|doc| doc.metadata.as_ref());
            let is_subtask =
                task_metadata.is_some_and(|metadata| metadata.parent_task_uid.is_some());
            let approved_intent_mode = task_metadata
                .and_then(|metadata| metadata.git_intent.as_ref())
                .map(|intent| intent.publication_mode);
            let (mut publication_mode, require_independent_checks) =
                self_improvement::publication_policy(self_improvement::PublicationPolicyOptions {
                    is_self_improvement: self_improvement_task,
                    explicit_publish,
                    is_subtask,
                    requested_changes,
                    auto_publish: p.queue.auto_publish,
                    require_independent_checks: p.queue.require_independent_checks,
                    lifecycle_gate_refresh,
                    approved_intent_mode,
                });
            if qa_correction {
                publication_mode = crate::core::implementation::PublicationMode::HoldForReview;
            }
            let user_context = p
                .task_documents
                .iter()
                .find(|document| document.path == ticket)
                .map(|document| {
                    implementation_decision::task_context(&p.state.planning_store, document)
                })
                .transpose();
            let user_context = match user_context {
                Ok(context) => context.flatten(),
                Err(error) => {
                    p.queue.last_error =
                        format!("Cannot build the validated task decision context: {error:#}");
                    return;
                }
            };
            let Some(harness) =
                capability_refresh::select_for_ticket(p, &ticket, &mut self.task_harness, manual)
            else {
                return;
            };
            let Some(queue_start) = queue_state::begin(p, &ticket, manual) else {
                return;
            };
            let saved_failure = queue_start.previous_queue.blocked.get(&ticket);
            let saved_review_refresh_resume = saved_failure
                .is_some_and(crate::core::implementation::is_code_review_refresh_failure);
            if saved_review_refresh_resume && !queue_start.resuming {
                p.queue = queue_start.previous_queue;
                p.queue.last_error =
                    "Automatic CodeReviewer recovery requires the blocked verified task state; no task was started.".into();
                if let Err(error) = p.queue.save(&p.state.planning_store.root) {
                    p.queue
                        .last_error
                        .push_str(&format!("\nCannot restore queue state: {error:#}"));
                }
                p.queue.in_flight.remove(&ticket);
                if p.active_implementations.is_empty() {
                    p.queue_lock = None;
                }
                return;
            }
            if queue_start.resuming {
                let previous_failure = queue_start.previous_queue.blocked.get(&ticket);
                match crate::core::implementation::mark_resume_started_for_action_with_verification_recovery(
                    &p.state.planning_store.root,
                    &ticket,
                    manual,
                    previous_failure,
                ) {
                    Ok(Some(state)) => {
                        let failure = queue_start.previous_queue.blocked.get(&ticket);
                        let persisted_review_fence =
                            match capability_refresh::persist_review_refresh_resume(
                                &p.state.planning_store.root,
                                &ticket,
                                &state,
                                failure,
                            ) {
                                Ok(persisted) => persisted,
                                Err(error) => {
                                    p.queue = queue_start.previous_queue;
                                    p.queue.last_error = format!(
                                        "Cannot persist the review-only recovery fence: {error:#}"
                                    );
                                    if let Err(save_error) =
                                        p.queue.save(&p.state.planning_store.root)
                                    {
                                        p.queue.last_error.push_str(&format!(
                                            "\nCannot restore queue state: {save_error:#}"
                                        ));
                                    }
                                    p.queue.in_flight.remove(&ticket);
                                    if p.active_implementations.is_empty() {
                                        p.queue_lock = None;
                                    }
                                    return;
                                }
                            };
                        if saved_review_refresh_resume && !persisted_review_fence {
                            p.queue = queue_start.previous_queue;
                            p.queue.last_error =
                                "The saved CodeReviewer recovery is missing its typed fence; no task was started.".into();
                            if let Err(error) = p.queue.save(&p.state.planning_store.root) {
                                p.queue
                                    .last_error
                                    .push_str(&format!("\nCannot restore queue state: {error:#}"));
                            }
                            p.queue.in_flight.remove(&ticket);
                            if p.active_implementations.is_empty() {
                                p.queue_lock = None;
                            }
                            return;
                        }
                        p.implementation_states.insert(ticket.clone(), state);
                    }
                    Ok(None) if saved_review_refresh_resume => {
                        p.queue = queue_start.previous_queue;
                        p.queue.last_error =
                            "The saved verified CodeReviewer task state disappeared before recovery; no task was started.".into();
                        if let Err(error) = p.queue.save(&p.state.planning_store.root) {
                            p.queue
                                .last_error
                                .push_str(&format!("\nCannot restore queue state: {error:#}"));
                        }
                        p.queue.in_flight.remove(&ticket);
                        if p.active_implementations.is_empty() {
                            p.queue_lock = None;
                        }
                        return;
                    }
                    Ok(None) => {}
                    Err(error) => {
                        p.queue = queue_start.previous_queue;
                        p.queue.last_error =
                            format!("Cannot record the resumed attempt: {error:#}");
                        if let Err(save_error) = p.queue.save(&p.state.planning_store.root) {
                            p.queue
                                .last_error
                                .push_str(&format!("\nCannot restore queue state: {save_error:#}"));
                        }
                        p.queue.in_flight.remove(&ticket);
                        if p.active_implementations.is_empty() {
                            p.queue_lock = None;
                        }
                        return;
                    }
                }
            }
            super::queue_wait::record(queue_start.task_id.as_deref(), queue_start.wait_ms);
            self_improvement::record_start_notice(&mut p.activity, &ticket);
            p.remember_chat(vec![ChatMessage::new(
                ChatRole::System,
                format!(
                    "Assigned {ticket}; the worker will verify and {}.",
                    self_improvement::start_message(
                        explicit_publish && !lifecycle_gate_refresh,
                        publication_mode,
                        p.queue.auto_build,
                    )
                ),
                None,
            )]);
            let task_uid = p
                .task_documents
                .iter()
                .find(|doc| doc.path == ticket)
                .and_then(|doc| doc.metadata.as_ref())
                .map(|metadata| metadata.uid.clone());
            let progress = p.activity.tasks.entry(ticket.clone()).or_default();
            if let Some(task_uid) = task_uid {
                progress.begin_task_run(task_uid);
            }
            progress.activity = Some("Starting implementation…".into());
            progress.telemetry = crate::harness::ActivityTelemetry {
                started_ms: Some(chrono::Utc::now().timestamp_millis()),
                ..Default::default()
            };
            p.activity.mark_ticket_dirty(&ticket);
            p.save_task_activity(&ticket);
            p.bind_task_conversation_identities();
            let route_label = harness.label();
            if let Some(progress) = p.activity.tasks.get_mut(&ticket) {
                progress.selected_route = Some(route_label.clone());
            }
            p.active_implementations.insert(
                ticket.clone(),
                crate::core::implementation::Controller::start_project_with_store_and_policy_and_claim_request(
                    crate::core::implementation::ProjectStartRequest {
                        planning_store: p.state.planning_store.clone(),
                        state_root: p.state.planning_store.root.clone(),
                        code_root: p.state.repo_root.clone(),
                        target_repo,
                        ticket,
                        policy: crate::core::implementation::StartPolicy {
                        publication_mode,
                        require_independent_checks,
                        },
                        user_context,
                        harness,
                        claim_request,
                        computer_use,
                    },
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::explicit_publish_for_start;
    use crate::core::implementation::ImplementationStatus as Status;

    #[test]
    fn qa_correction_resume_never_inherits_manual_publication_intent() {
        assert!(explicit_publish_for_start(
            false,
            false,
            true,
            Some(Status::AwaitingApproval)
        ));
        assert!(!explicit_publish_for_start(
            true,
            false,
            true,
            Some(Status::AwaitingApproval)
        ));
        assert!(!explicit_publish_for_start(
            true,
            true,
            true,
            Some(Status::AwaitingApproval)
        ));
        assert!(!explicit_publish_for_start(
            true,
            false,
            false,
            Some(Status::ReadyToPublish)
        ));
    }
}
