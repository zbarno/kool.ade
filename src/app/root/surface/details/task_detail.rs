use super::*;
mod interrupted_guidance;
mod ownership;

impl KooladeApp {
    pub(in crate::app::root::surface) fn task_detail_for_surface(
        &mut self,
        ticket: &str,
    ) -> Option<crate::ui::task_detail::ViewModel> {
        let (
            implementation,
            implementation_active,
            queued_failure,
            failure_disposition,
            messages,
            progress,
            conversation_active,
            conversation_error,
            task_status,
            draft,
            auto_build,
            can_start,
            lifecycle_pr,
        ) = match &self.screen {
            Screen::Connected(project) => (
                project.implementation_states.get(ticket).cloned(),
                project.active_implementations.contains_key(ticket),
                project
                    .queue
                    .blocked
                    .get(ticket)
                    .map(|failure| failure.message.clone()),
                project
                    .queue
                    .blocked
                    .get(ticket)
                    .map(|failure| failure.recovery),
                project
                    .task_chats
                    .messages
                    .get(ticket)
                    .map(|messages| messages.to_vec())
                    .unwrap_or_default(),
                project.activity.tasks.get(ticket).cloned(),
                project.task_turns.contains_key(ticket),
                project.task_chats.error.clone(),
                project
                    .task_documents
                    .iter()
                    .find(|document| document.path == ticket)
                    .and_then(|document| document.task_state.as_ref())
                    .map(|state| state.status),
                project
                    .task_chats
                    .drafts
                    .get(ticket)
                    .cloned()
                    .unwrap_or_default(),
                project.queue.auto_build,
                project.active_implementations.len() < project.queue.max_parallel.clamp(1, 8),
                lifecycle_pr::for_ticket(project, ticket),
            ),
            Screen::Welcome => return None,
        };
        let (lifecycle_pr_work_uid, lifecycle_pr_status, lifecycle_pr_error) = lifecycle_pr;
        let lifecycle_spec_proposal = match &self.screen {
            Screen::Connected(project) => lifecycle_spec::for_ticket(project, ticket),
            Screen::Welcome => None,
        };
        let (lifecycle, lifecycle_error) = match &self.screen {
            Screen::Connected(project) => lifecycle_ui::for_ticket(project, ticket),
            Screen::Welcome => (None, None),
        };
        let runtime_capability = match &self.screen {
            Screen::Connected(project) => runtime_capability::for_ticket(project, ticket),
            Screen::Welcome => None,
        };
        let runtime_qa_scenario_proposal = match &self.screen {
            Screen::Connected(project) => runtime_qa_scenario_proposal::for_ticket(project, ticket),
            Screen::Welcome => None,
        };
        let qa_correction_resume_available = match &self.screen {
            Screen::Connected(project) => {
                crate::app::root::qa_correction::resume_available(project, ticket)
            }
            Screen::Welcome => false,
        };
        let (runtime_qa_applicability_proposal, runtime_qa_applicability_error) = match &self.screen
        {
            Screen::Connected(project) => {
                match runtime_qa_applicability_proposal::for_ticket(project, ticket) {
                    Ok(proposal) => (proposal, None),
                    Err(error) => (None, Some(error)),
                }
            }
            Screen::Welcome => (None, None),
        };
        let runtime_qa_applicability_reviewing = match &self.screen {
            Screen::Connected(project) => {
                project.activity.runtime_qa_applicability_review.is_some()
            }
            Screen::Welcome => false,
        };
        let failure = queued_failure.or_else(|| {
            (!implementation_active)
                .then(|| {
                    implementation
                        .as_ref()
                        .filter(|record| {
                            record.status
                                == crate::core::implementation::ImplementationStatus::Blocked
                        })
                        .map(|record| record.detail.clone())
                })
                .flatten()
        });
        let (implementation_metrics, feature_metrics) = match &self.screen {
            Screen::Connected(project) => telemetry::reports(project, ticket),
            Screen::Welcome => (None, None),
        };
        let target_key = match &self.screen {
            Screen::Connected(project) => super::super::super::task_target::key(project, ticket),
            Screen::Welcome => ticket.to_owned(),
        };
        let (environment, settings_error) =
            crate::persistence::execution_environment_settings::load();
        let target_preference = environment
            .task_targets
            .get(&target_key)
            .cloned()
            .unwrap_or_else(|| environment.default_target.clone());
        let task_capabilities = environment
            .task_capabilities
            .get(&target_key)
            .copied()
            .unwrap_or_default();
        let task_allowed_targets = environment
            .task_allowed_targets
            .get(&target_key)
            .cloned()
            .unwrap_or_default();
        let mut target_choices =
            target_choices::build(&target_preference, settings_error.as_deref());
        target_choices::apply_task_requirements(&mut target_choices, task_capabilities);
        let remote_private_file_workers = target_choices
            .iter()
            .filter(|choice| choice.available)
            .filter_map(|choice| match &choice.preference {
                crate::execution::contract::TargetPreference::Worker(worker_id) => {
                    Some(crate::ui::task_detail::RemotePrivateFileGrantWorker {
                        worker_id: worker_id.clone(),
                        destination: choice.label.clone(),
                    })
                }
                _ => None,
            })
            .collect();
        let (
            remote_private_file_candidates,
            remote_private_file_candidates_error,
            remote_private_file_candidates_loading,
        ) = match &self.screen {
            Screen::Connected(project) => {
                private_file_grants::for_task(project, ticket, implementation.as_ref())
            }
            Screen::Welcome => (Vec::new(), None, false),
        };
        let grant_identity = implementation.as_ref().and_then(|implementation| {
            implementation.workspace_uid.as_ref().map(|project_id| {
                (
                    project_id.clone(),
                    implementation
                        .task_uid
                        .clone()
                        .unwrap_or_else(|| match &self.screen {
                            Screen::Connected(project) => {
                                super::super::super::task_target::key(project, ticket)
                            }
                            Screen::Welcome => ticket.to_owned(),
                        }),
                )
            })
        });
        let (remote_private_file_grants, remote_private_file_grants_error) = match grant_identity {
            Some((project_id, task_id)) => {
                match crate::persistence::remote_private_file_grants::active_for_task(
                    &crate::persistence::state_root(),
                    &project_id,
                    &task_id,
                    crate::persistence::harness_settings::current_unix_ms(),
                ) {
                    Ok(grants) => (
                        grants
                            .into_iter()
                            .map(|grant| crate::ui::task_detail::RemotePrivateFileGrantView {
                                grant_id: grant.grant_id,
                                worker_id: grant.worker_id,
                                files: grant
                                    .files
                                    .into_iter()
                                    .map(|file| (file.path, file.data_class))
                                    .collect(),
                                expires_at_unix_ms: grant.expires_at_unix_ms,
                            })
                            .collect(),
                        None,
                    ),
                    Err(error) => (Vec::new(), Some(error.to_string())),
                }
            }
            None => (
                Vec::new(),
                Some("Task workspace identity is unavailable".into()),
            ),
        };
        let execution_task_id = match &self.screen {
            Screen::Connected(project) => super::super::super::task_target::key(project, ticket),
            Screen::Welcome => ticket.to_owned(),
        };
        let (execution_evidence, execution_evidence_error) =
            if uuid::Uuid::parse_str(&execution_task_id)
                .is_ok_and(|id| id.hyphenated().to_string() == execution_task_id)
            {
                match crate::persistence::execution_records::latest_for_task_display(
                    &execution_task_id,
                ) {
                    Ok(record) => (record, None),
                    Err(error) => (None, Some(error)),
                }
            } else {
                (None, None)
            };
        let (remote_execution_telemetry, remote_execution_telemetry_error) =
            execution_evidence::remote_telemetry(execution_evidence.as_ref(), &execution_task_id);
        let attention = failure
            .as_deref()
            .and_then(|detail| self.attention_view(ticket, detail));
        let base = if implementation_active {
            crate::core::implementation::board_column(implementation.as_ref(), true)
        } else if let Some(status) = task_status {
            status.board_column()
        } else if failure.is_some() {
            3
        } else {
            crate::core::implementation::board_column(implementation.as_ref(), false)
        };
        let cancelled = ownership::cancelled(self, ticket);
        let board_column = if cancelled {
            4
        } else if implementation_active {
            base
        } else {
            crate::ui::task_chat::board_column(base, &messages, conversation_active)
        };
        let answer_context = match &self.screen {
            Screen::Connected(project) => failure
                .as_deref()
                .map(|detail| {
                    crate::core::attention::answer_context(&project.state.repo_root, ticket, detail)
                })
                .or_else(|| {
                    let record = implementation.as_ref()?;
                    if implementation_active
                        || auto_build
                        || record.status
                            != crate::core::implementation::ImplementationStatus::Implementing
                    {
                        return None;
                    }
                    use sha2::Digest as _;
                    let snapshot = crate::core::implementation::serialize_state(record).ok()?;
                    let snapshot_sha256 = format!("{:x}", sha2::Sha256::digest(&snapshot));
                    Some(
                        crate::app::root::implementation_decision::interrupted_context(
                            &project.state.repo_root,
                            ticket,
                            &record.detail,
                            &snapshot_sha256,
                        ),
                    )
                }),
            Screen::Welcome => None,
        };
        let interrupted_guidance = match (&self.screen, implementation.as_ref()) {
            (Screen::Connected(project), Some(record)) => interrupted_guidance::binding(
                project,
                ticket,
                record,
                lifecycle.as_ref(),
                implementation_active,
                conversation_active,
                auto_build,
            ),
            _ => None,
        };
        Some(crate::ui::task_detail::ViewModel {
            interrupted_guidance,
            answer_context,
            implementation,
            implementation_active,
            failure,
            failure_disposition,
            attention,
            messages,
            progress,
            conversation_active,
            conversation_error,
            task_status,
            board_column,
            can_start: can_start && !cancelled,
            cancelled,
            task_intent_uid: ownership::intent(self, ticket),
            auto_build,
            draft,
            activity_samples: self.activity_samples(Some(ticket)),
            activity_active: self.activity_active(ticket),
            implementation_metrics,
            feature_metrics,
            target_preference,
            task_capabilities,
            task_allowed_targets,
            target_choices,
            remote_private_file_candidates,
            remote_private_file_candidates_error,
            remote_private_file_candidates_loading,
            remote_private_file_workers,
            remote_private_file_grants,
            remote_private_file_grants_error,
            execution_evidence,
            execution_evidence_error,
            remote_execution_telemetry,
            remote_execution_telemetry_error,
            lifecycle_pr_work_uid,
            lifecycle_pr_status,
            lifecycle_pr_error,
            lifecycle_spec_proposal,
            runtime_capability,
            lifecycle,
            lifecycle_error,
            runtime_qa_scenario_proposal,
            qa_correction_resume_available,
            runtime_qa_applicability_proposal,
            runtime_qa_applicability_error,
            runtime_qa_applicability_reviewing,
        })
    }
}
