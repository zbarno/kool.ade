use super::super::super::KooladeApp;
use crate::ui::task_detail::Command as TaskDetailCommand;

pub(super) fn dispatch(app: &mut KooladeApp, command: TaskDetailCommand) {
    match command {
        TaskDetailCommand::UpdateDraft { ticket, draft } => {
            if let crate::app::root::Screen::Connected(project) = &mut app.screen {
                project.task_chats.drafts.insert(ticket, draft);
            }
        }
        TaskDetailCommand::SubmitReply {
            ticket,
            draft,
            decision,
        } => {
            let previous = if let crate::app::root::Screen::Connected(project) = &mut app.screen {
                project.task_chats.drafts.insert(ticket.clone(), draft.clone())
            } else { None };
            if decision {
                if app.submit_implementation_decision(&ticket) {
                    app.start_implementation(ticket.clone(), true);
                }
            } else {
                app.submit_task_reply(&ticket);
            }
            // Inline cards have their own payload. Preserve any unrelated
            // question still being composed, including when a save fails.
            if let Some(previous) = previous.filter(|previous| previous != &draft)
                && let crate::app::root::Screen::Connected(project) = &mut app.screen {
                project.task_chats.drafts.insert(ticket, previous);
            }
        }
        TaskDetailCommand::SubmitInterruptedGuidance {
            ticket,
            draft,
            binding,
        } => {
            let previous = if let crate::app::root::Screen::Connected(project) = &mut app.screen {
                project.task_chats.drafts.get(&ticket).cloned()
            } else {
                None
            };
            if app.submit_interrupted_implementation_guidance(&ticket, &draft, &binding) {
                app.start_implementation(ticket.clone(), true);
            }
            if let Some(previous) = previous.filter(|previous| previous != &draft)
                && let crate::app::root::Screen::Connected(project) = &mut app.screen
            {
                project.task_chats.drafts.insert(ticket, previous);
            }
        }
        TaskDetailCommand::SubmitConsolidatedRepairApproval {
            ticket,
            draft,
            binding,
        } => {
            app.submit_consolidated_repair_approval(&ticket, &draft, &binding);
        }
        TaskDetailCommand::AdoptCorrectivePlan { ticket, binding, instructions } => {
            app.adopt_corrective_plan(&ticket, &binding, &instructions);
        }

        TaskDetailCommand::AskQuestion { ticket, draft } => {
            let previous = if let crate::app::root::Screen::Connected(project) = &mut app.screen {
                project.task_chats.drafts.insert(ticket.clone(), draft.clone())
            } else { None };
            app.submit_task_reply_mode(&ticket, true);
            if let Some(previous) = previous.filter(|previous| previous != &draft)
                && let crate::app::root::Screen::Connected(project) = &mut app.screen {
                project.task_chats.drafts.insert(ticket, previous);
            }
        }
        TaskDetailCommand::RetryChatSave => app.retry_task_chat_save(),
        TaskDetailCommand::RetryExplanation { ticket, detail } => {
            app.retry_attention(&ticket, &detail)
        }
        TaskDetailCommand::CancelTask { ticket } => app.cancel_board_work(&ticket),
        TaskDetailCommand::StartOrResume { ticket } => app.start_implementation(ticket, true),
        TaskDetailCommand::PublishLifecyclePr { ticket } => app.publish_lifecycle_pr(&ticket),
        TaskDetailCommand::ApproveSpecReconciliation {
            ticket,
            expected_revision,
            proposal_sha256,
            base_spec_sha256,
        } => match &mut app.screen {
            crate::app::root::Screen::Connected(project) => {
                match crate::app::root::spec_reconciliation::apply_approved_delta(
                    project,
                    &ticket,
                    expected_revision,
                    &proposal_sha256,
                    &base_spec_sha256,
                ) {
                    Ok(()) => app.toasts.success(
                        "Approved documentation PR opened. The documents become published only after the protected PR is merged.",
                    ),
                    Err(error) => app.toasts.warning(error),
                }
            }
            crate::app::root::Screen::Welcome => app
                .toasts
                .warning("Connect a project before approving specification changes."),
        },
        TaskDetailCommand::RequestCorrectedSpecProposal {
            ticket,
            expected_revision,
            proposal_sha256,
            base_spec_sha256,
        } => match &mut app.screen {
            crate::app::root::Screen::Connected(project) => {
                match crate::app::root::spec_reconciliation::request_corrected_proposal(
                    project,
                    &ticket,
                    expected_revision,
                    &proposal_sha256,
                    &base_spec_sha256,
                ) {
                    Ok(()) => app.toasts.success("Requested a corrected proposal. It will return for review."),
                    Err(error) => app.toasts.warning(error),
                }
            }
            crate::app::root::Screen::Welcome => app.toasts.warning("Connect a project before requesting a corrected proposal."),
        },
        TaskDetailCommand::AuthorizeDependency {
            ticket,
            request_id,
            scope,
        } => app.authorize_dependency_request(&ticket, &request_id, scope),
        TaskDetailCommand::DenyDependency { ticket, request_id } => {
            app.deny_dependency_request(&ticket, &request_id)
        }
        TaskDetailCommand::SetExecutionTarget { ticket, preference } => {
            let task_key = match &app.screen {
                crate::app::root::Screen::Connected(project) => {
                    super::super::super::task_target::key(project, &ticket)
                }
                crate::app::root::Screen::Welcome => ticket.clone(),
            };
            match crate::persistence::execution_environment_settings::save_task_target(
                &task_key, preference,
            ) {
                Ok(()) => app
                    .toasts
                    .success("Saved task execution target preference"),
                Err(error) => app
                    .toasts
                    .warning(format!("Could not save task execution target: {error}")),
            }
        }
        TaskDetailCommand::SetTaskCapabilities {
            ticket,
            requirements,
        } => {
            let task_key = match &app.screen {
                crate::app::root::Screen::Connected(project) => {
                    super::super::super::task_target::key(project, &ticket)
                }
                crate::app::root::Screen::Welcome => ticket.clone(),
            };
            match crate::persistence::execution_environment_settings::save_task_capabilities(
                &task_key,
                requirements,
            ) {
                Ok(()) => app.toasts.success("Saved task target capability requirements"),
                Err(error) => app.toasts.warning(format!(
                    "Could not save task target capability requirements: {error}"
                )),
            }
        }
        TaskDetailCommand::SetTaskAllowedTargets { ticket, targets } => {
            let task_key = match &app.screen {
                crate::app::root::Screen::Connected(project) => {
                    super::super::super::task_target::key(project, &ticket)
                }
                crate::app::root::Screen::Welcome => ticket.clone(),
            };
            match crate::persistence::execution_environment_settings::save_task_allowed_targets(
                &task_key, targets,
            ) {
                Ok(()) => app.toasts.success("Saved task target constraints"),
                Err(error) => app
                    .toasts
                    .warning(format!("Could not save task target constraints: {error}")),
            }
        }
        TaskDetailCommand::GrantRemotePrivateFiles {
            ticket,
            worker_id,
            paths,
        } => app.record_remote_private_file_grant(&ticket, &worker_id, &paths),
        TaskDetailCommand::RevokeRemotePrivateFileGrant { ticket, grant_id } => {
            app.revoke_remote_private_file_grant(&ticket, &grant_id)
        }
        TaskDetailCommand::DiscoverRuntimeTargets { ticket } => {
            app.discover_runtime_targets(&ticket)
        }
        TaskDetailCommand::SelectRuntimeTarget {
            ticket,
            target_id,
            expected_manifest_revision,
        } => app.select_runtime_target(&ticket, &target_id, expected_manifest_revision),
        TaskDetailCommand::ApproveRuntimeRecipe {
            ticket,
            target_id,
            operation,
            approval_proof,
            executable_id,
            argv_lines,
            artifact_paths,
            readiness_port,
            readiness_path,
            expected_manifest_revision,
        } => app.approve_runtime_recipe(
            &ticket,
            &target_id,
            operation,
            approval_proof,
            &executable_id,
            &argv_lines,
            &artifact_paths,
            &readiness_port,
            &readiness_path,
            expected_manifest_revision,
        ),
        TaskDetailCommand::ApplyRuntimeAdapter {
            ticket,
            target_id,
            operation,
            expected_manifest_revision,
        } => app.apply_runtime_adapter(
            &ticket,
            &target_id,
            operation,
            expected_manifest_revision,
        ),
        TaskDetailCommand::RetryLegacyRuntimeTest {
            ticket,
            task_id,
            target_id,
            receipt_id,
            expected_task_revision,
        } => {
            let result = match &mut app.screen {
                crate::app::root::Screen::Connected(project) => (|| {
                    if project.activity.runtime_recipe_worker.is_some() {
                        return Err("A runtime recipe attempt is already active.".to_owned());
                    }
                    let binding = crate::app::root::runtime_binding::Binding::resolve(project, &ticket)?;
                    if binding.task != task_id {
                        return Err("The task binding changed; refresh Task Details before retrying.".to_owned());
                    }
                    let task = crate::core::lifecycle::LifecycleStore::new(
                        &project.state.planning_store,
                    )
                    .task_for_planning_item(&binding.task)
                    .map_err(|error| error.to_string())?
                    .ok_or_else(|| "The lifecycle task is unavailable.".to_owned())?;
                    let worker = crate::app::root::tick::activity::runtime_qa::recipe_queue::
                        retry_legacy_test(
                            project,
                            &task,
                            expected_task_revision,
                            &target_id,
                            &receipt_id,
                        )?;
                    project.activity.runtime_recipe_worker = Some(worker);
                    Ok("One fresh Test attempt was authorized for the reviewed task revision.".to_owned())
                })(),
                crate::app::root::Screen::Welcome => {
                    Err("Connect a project before retrying a runtime Test.".to_owned())
                }
            };
            match result {
                Ok(message) => app.toasts.success(message),
                Err(error) => app.toasts.warning(error),
            }
        }
        TaskDetailCommand::AddRuntimeTarget {
            ticket,
            app_surface,
            project_relative_root,
            fixture_ref,
            artifact_paths,
            build,
            test,
            start,
            required_dependencies,
            approval_proof,
            readiness_port,
            readiness_path,
            expected_manifest_revision,
        } => app.add_runtime_target(
            &ticket,
            app_surface,
            &project_relative_root,
            &fixture_ref,
            &artifact_paths,
            &build,
            &test,
            &start,
            &required_dependencies,
            approval_proof,
            &readiness_port,
            &readiness_path,
            expected_manifest_revision,
        ),
    }
}
