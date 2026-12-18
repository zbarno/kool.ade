use super::super::{KooladeApp, Screen};
use crate::ui::ApplicationCommand;
mod code_review;
mod computer_use_task;
mod readiness;
mod task_detail;

impl KooladeApp {
    pub(in crate::app::root) fn dispatch_ui_command(&mut self, command: ApplicationCommand) {
        match command {
            ApplicationCommand::ResolvePlanOwnership { card_uid, feature_uid, canonical_uid, canonical_cycle_uid, competing_uid, competing_cycle_uid } => {
                match &mut self.screen {
                    Screen::Connected(project) => match crate::app::root::ownership_resolution::apply(project, card_uid.as_deref(), &feature_uid, &canonical_uid, &canonical_cycle_uid, &competing_uid, &competing_cycle_uid) {
                        Ok(()) => self.toasts.success("Competing task detached from this feature. Its task, cycle, and history remain intact."),
                        Err(error) => self.toasts.warning(error),
                    },
                    Screen::Welcome => self.toasts.warning("Connect a project before resolving plan ownership."),
                }
            }
            ApplicationCommand::ComputerUseTask { task_id, session_id, action } => {
                computer_use_task::dispatch(self, &task_id, &session_id, action)
            }
            ApplicationCommand::PublishInitialProductSpecification => match &mut self.screen {
                Screen::Connected(project) => {
                    match crate::app::root::spec_reconciliation::publish_initial_product_specification(project) {
                        Ok(url) => self.toasts.success(format!("Initial specification PR opened: {url}")),
                        Err(error) => self.toasts.warning(error),
                    }
                }
                Screen::Welcome => self.toasts.warning("Connect a code repository before publishing its initial specification."),
            },
            ApplicationCommand::RequestProductBaselineEvidence { review_id, repository_id } => match &mut self.screen {
                Screen::Connected(project) => {
                    if project.state.repositories.target_if_available(&project.state.planning_store, &project.state.repo_root, &repository_id).ok().flatten().is_none() {
                        self.toasts.warning("That repository has no validated local checkout to review.");
                        return;
                    }
                    project.activity.pending_baseline_review = Some(crate::app::manager::BaselineReviewRequest {
                        review_id,
                        repository_id: repository_id.clone(),
                    });
                    project.activity.pending.push(format!("Product baseline evidence review: the user asked to adopt the selected repository ({repository_id}). Use only its revision-aware profile and bounded koolade_investigate evidence for exact relevant source, documentation, test, and deployment paths. Report only observed behavior with repository, ref, commit SHA, path, and test references; identify omitted scope and unknowns; do not infer absence from an incomplete README or scan. Ask only genuine product-intent, risk-acceptance, or permission choices. Keep proposed product changes private until separately reviewed."));
                    project.activity.last_update = None;
                }
                Screen::Welcome => self.toasts.warning("Connect a code repository before reviewing it for product-baseline evidence."),
            },
            ApplicationCommand::OpenSpecificationTrace {
                feature_uid,
                kind,
                reference,
            } => match &mut self.screen {
                Screen::Connected(project) => {
                    if let Err(error) = crate::app::root::specification_trace_navigation::open(
                        project,
                        &feature_uid,
                        kind,
                        &reference,
                    ) {
                        self.toasts.warning(error);
                    }
                }
                Screen::Welcome => self
                    .toasts
                    .warning("Connect a project before opening specification trace records."),
            },
            ApplicationCommand::CloseSpecificationTrace => {
                if let Screen::Connected(project) = &mut self.screen {
                    project.specification_trace_navigation = None;
                }
            }
            ApplicationCommand::GenerateRuntimeQaScenarios { ticket } => {
                self.generate_runtime_qa_scenarios(&ticket, 0, "", String::new())
            }
            ApplicationCommand::GenerateRuntimeQaScenariosWithObservations { ticket, expected_task_revision, qa_run_id, observations } => {
                self.generate_runtime_qa_scenarios(&ticket, expected_task_revision, &qa_run_id, observations)
            }
            ApplicationCommand::PrepareEmptyDesktopQaFixture { ticket, expected_task_revision } => {
                self.prepare_empty_desktop_qa_fixture(&ticket, expected_task_revision)
            }
            ApplicationCommand::ReviseRuntimeQaScenarios { ticket, expected_task_revision, proposal_sha256, feedback } => {
                self.revise_runtime_qa_scenarios(&ticket, expected_task_revision, &proposal_sha256, feedback)
            }
            ApplicationCommand::ApproveRuntimeQaScenarios {
                ticket,
                expected_task_revision,
                proposal_sha256,
            } => {
                self.approve_runtime_qa_scenarios(&ticket, expected_task_revision, &proposal_sha256)
            }
            ApplicationCommand::AuthorizeQaCorrection { ticket, expected_task_revision, qa_run_id, proposal_sha256, guidance } => {
                self.authorize_qa_correction(&ticket, expected_task_revision, &qa_run_id, &proposal_sha256, &guidance)
            }
            ApplicationCommand::ResumeAuthorizedQaCorrection { ticket } => {
                self.resume_authorized_qa_correction(&ticket)
            }
            ApplicationCommand::ApproveRuntimeQaComputerScenarios {
                ticket,
                expected_task_revision,
                proposal_sha256,
            } => self.approve_runtime_qa_computer_scenarios(
                &ticket,
                expected_task_revision,
                &proposal_sha256,
            ),
            ApplicationCommand::ReviewRuntimeQaApplicability { ticket } => {
                self.review_runtime_qa_applicability(&ticket)
            }
            ApplicationCommand::ApproveRuntimeQaApplicability {
                ticket,
                expected_task_revision,
                proposal_sha256,
            } => self.approve_runtime_qa_applicability(
                &ticket,
                expected_task_revision,
                &proposal_sha256,
            ),
            ApplicationCommand::DecideFeatureSpecDelta {
                feature_uid,
                requirement_id,
                expected_sequence,
                adopt,
            } => match &mut self.screen {
                Screen::Connected(project) => {
                    match crate::app::root::spec_reconciliation::decide_feature_delta(
                        project,
                        &feature_uid,
                        &requirement_id,
                        expected_sequence,
                        adopt,
                    ) {
                        Ok(()) => self.toasts.success(if adopt {
                            "Feature target adopted into a private proposal; source documentation is unchanged until its reviewed PR is merged."
                        } else {
                            "Feature proposal declined."
                        }),
                        Err(error) => self.toasts.warning(error),
                    }
                }
                Screen::Welcome => self
                    .toasts
                    .warning("Connect a project before reviewing feature target changes."),
            },
            ApplicationCommand::PrepareTaskChat { key } => self.prepare_task_chat(&key),
            ApplicationCommand::SendTaskReply { key } => self.submit_task_reply(&key),
            ApplicationCommand::SendImplementationDecision { key } => {
                self.submit_implementation_decision(&key);
            }
            ApplicationCommand::CancelTaskReply { key } => self.cancel_task_reply(&key),
            ApplicationCommand::RetryTaskChatSave => self.retry_task_chat_save(),
            ApplicationCommand::RetrySetupCheck => self.refresh_setup_attention(true),
            ApplicationCommand::SendBootstrapConversationMessage { task_id } => {
                self.send_bootstrap_conversation_message(&task_id)
            }
            ApplicationCommand::CancelBootstrapConversation { task_id } => {
                self.cancel_bootstrap_conversation(&task_id)
            }
            ApplicationCommand::ApplyBootstrapSuggestion {
                task_id,
                generation,
            } => self.apply_bootstrap_suggestion(&task_id, generation),
            ApplicationCommand::RequestSetupTaskFix { task_id } => {
                self.request_setup_task_fix(&task_id)
            }
            ApplicationCommand::ApproveSetupTaskFix { task_id } => {
                self.approve_setup_task_fix(&task_id)
            }
            ApplicationCommand::StartSetupFlow => self.start_setup_flow_cmd(),
            ApplicationCommand::PauseSetupFlow => self.pause_setup_flow_cmd(),
            ApplicationCommand::StopSetupFlow => self.stop_setup_flow_cmd(),
            ApplicationCommand::DeclineSetupOperation { task_id } => {
                self.decline_setup_operation_cmd(&task_id)
            }
            ApplicationCommand::CreatePlanningTask {
                kind,
                description,
                parent_uid,
                issue_source,
                git_intents,
                routing_overrides,
            } => {
                self.create_planning_task(
                    kind,
                    &description,
                    parent_uid,
                    issue_source,
                    git_intents,
                    routing_overrides,
                );
            }
            ApplicationCommand::ApproveTaskGitIntent {
                ticket,
                repository_id,
                selection,
            } => self.approve_task_git_intent(&ticket, &repository_id, selection),
            ApplicationCommand::ApproveFeatureGitIntents {
                work_key,
                feature_id,
                selections,
            } => match self.approve_feature_git_intents(&work_key, &feature_id, selections) {
                Ok(()) => self
                    .toasts
                    .success("Repository Git intent approved for task generation."),
                Err(error) => self.toasts.warning(error),
            },
            ApplicationCommand::StartTaskIntentFollowUp { root_uid, goal } => {
                self.start_task_intent_follow_up(&root_uid, &goal);
            }
            ApplicationCommand::RestoreTaskIntent { root_uid } => {
                self.restore_task_intent(&root_uid);
            }
            ApplicationCommand::DrainTaskChatSaves => self.drain_task_chat_saves(),
            ApplicationCommand::CancelTask => self.cancel_task(),
            ApplicationCommand::SetMaxParallelTasks { count } => self.set_max_parallel_tasks(count),
            ApplicationCommand::SetAutoPlan { enabled } => self.set_auto_plan(enabled),
            ApplicationCommand::SetAutoBuild { enabled } => self.set_auto_build(enabled),
            ApplicationCommand::SetAutoPublish { enabled } => self.set_auto_publish(enabled),
            ApplicationCommand::SetRequireIndependentChecks { enabled } => {
                self.set_require_independent_checks(enabled)
            }
            ApplicationCommand::ArchiveTask { ticket } => self.archive_task(&ticket),
            ApplicationCommand::CancelWork { key } => self.cancel_board_work(&key),
            ApplicationCommand::ApproveCodeReviewRisk {
                work_id,
                task_uid,
                finding_id,
                subject_hash,
            } => self.approve_code_review_risk_command(work_id, task_uid, finding_id, subject_hash),
            ApplicationCommand::ApprovePublication { ticket } => self.approve_publication(&ticket),
            ApplicationCommand::RequestPublicationChanges { ticket } => {
                self.request_publication_changes(&ticket)
            }
            ApplicationCommand::ApproveReviewItem { id } => self.approve_review_item(&id),
            ApplicationCommand::AnswerClarification {
                uid,
                expected_revision,
                answer,
                selected_option,
            } => {
                self.answer_clarification(
                    &uid,
                    expected_revision,
                    &answer,
                    selected_option.as_deref(),
                );
            }
            ApplicationCommand::DeferClarification {
                uid,
                expected_revision,
                details,
            } => self.defer_clarification(&uid, expected_revision, details),
            ApplicationCommand::DecideOpportunity {
                uid,
                expected_revision,
                choice,
                explanation,
            } => self.decide_opportunity(&uid, expected_revision, choice, explanation),
            ApplicationCommand::RetryOpportunityPlanning {
                uid,
                expected_revision,
            } => self.retry_opportunity_planning(&uid, expected_revision),
            ApplicationCommand::ConfirmSelfImprovementInstallation {
                run_uid,
                expected_revision,
            } => self.confirm_self_improvement_installation(&run_uid, expected_revision),
            ApplicationCommand::SetOpportunityDiscoverySettings {
                settings,
                expected_revision,
            } => self.save_opportunity_discovery_settings(settings, expected_revision),
            ApplicationCommand::SnoozeOpportunity {
                uid,
                expected_revision,
                days,
            } => self.snooze_opportunity(&uid, expected_revision, days),
            ApplicationCommand::ApproveFeature { id } => self.approve_and_prepare_feature(&id),
            ApplicationCommand::ApproveFeatureForBoard { id } => {
                self.approve_feature_from_board(&id)
            }
            ApplicationCommand::RetryPlanReadiness { work_key, snapshot_hash } => {
                if let Screen::Connected(project) = &mut self.screen
                    && let Err(error) = crate::app::root::plan_confirmation_sync::retry_readiness(project, &work_key, &snapshot_hash)
                {
                    self.toasts.warning(error);
                }
            }
            ApplicationCommand::ReassessFeatureReadiness {
                feature_uid,
                snapshot_hash,
            } => self.reassess_feature_readiness(&feature_uid, &snapshot_hash),
            ApplicationCommand::RequestFeatureChanges { id, candidate_hash, purpose } => {
                self.request_feature_changes(&id, &candidate_hash, purpose)
            }
            ApplicationCommand::GenerateTasksForFeature {
                work_key,
                feature_id,
            } => self.start_task_generation(&work_key, &feature_id),
            ApplicationCommand::RenewFeaturePublicationConsent { authorization } => {
                if let Screen::Connected(project) = &mut self.screen {
                    match crate::app::root::feature_approval::publication::renew_consent(project, &authorization) {
                        Ok(()) => self.toasts.success("Publication consent renewed for the refreshed baseline"),
                        Err(error) => self.toasts.warning(format!("Publication consent was not renewed: {error}")),
                    }
                }
            }
            ApplicationCommand::CompareFeaturePlans { id } => self.start_comparison_turn(&id),
            ApplicationCommand::ChooseFeaturePlan { id, plan_id } => {
                self.choose_feature_plan(&id, &plan_id)
            }
            ApplicationCommand::DiscardFeaturePlans { id } => self.discard_feature_plans(&id),
            ApplicationCommand::SelectPlannerReference {
                work_key,
                relative_path,
                expected_revision,
            } => match &mut self.screen {
                Screen::Connected(project) => match crate::app::root::planner_reference::select(
                    project,
                    &work_key,
                    &relative_path,
                    &expected_revision,
                ) {
                    Ok(()) => self.toasts.success("Planner reference selected for this plan review."),
                    Err(error) => self.toasts.warning(format!("Could not select Planner reference: {error}")),
                },
                Screen::Welcome => self.toasts.warning("Connect a project before selecting a Planner reference."),
            },
            ApplicationCommand::ClearPlannerReference {
                work_key,
                expected_revision,
            } => match &mut self.screen {
                Screen::Connected(project) => match crate::app::root::planner_reference::clear(
                    project,
                    &work_key,
                    &expected_revision,
                ) {
                    Ok(()) => self.toasts.success("Planner reference removed from this plan review."),
                    Err(error) => self.toasts.warning(format!("Could not remove Planner reference: {error}")),
                },
                Screen::Welcome => self.toasts.warning("Connect a project before removing a Planner reference."),
            },
            ApplicationCommand::SpecificationChat(request) => {
                self.start_specification_chat(request)
            }
            ApplicationCommand::UserIntent(intent) => self.apply_user_intent(intent),
            ApplicationCommand::HeaderAction(action) => self.apply_header_action(action),
            ApplicationCommand::TaskDetail(command) => task_detail::dispatch(self, command),
        }
    }
}
