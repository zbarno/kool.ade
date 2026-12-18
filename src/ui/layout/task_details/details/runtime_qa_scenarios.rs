use crate::ui::{Surface, task_detail};
#[cfg(test)]
#[path = "runtime_qa_scenarios/tests.rs"]
mod tests;

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &mut dyn Surface,
    ticket: &str,
    view: &task_detail::ViewModel,
) {
    if view.qa_correction_resume_available {
        ui.group(|ui| {
            ui.label(crate::ui::theme::section_heading("Authorized QA correction"));
            ui.label("The correction is authorized and awaiting implementation resume. Its saved direction and reviewed task state will be checked again before dispatch.");
            if ui.button("Resume authorized correction").clicked() {
                surface.dispatch(crate::ui::ApplicationCommand::ResumeAuthorizedQaCorrection {
                    ticket: ticket.to_owned(),
                });
            }
        });
    }
    let Some(proposal) = view.runtime_qa_scenario_proposal.as_ref() else {
        return;
    };
    paint_proposal(ui, surface, ticket, proposal, true);
}

pub(in crate::ui::layout::task_details) fn paint_proposal(
    ui: &mut egui::Ui,
    surface: &mut dyn Surface,
    ticket: &str,
    proposal: &task_detail::RuntimeQaScenarioProposal,
    can_revise: bool,
) {
    if proposal.running {
        paint_running_status(ui);
        return;
    }
    if proposal.headless_workflow {
        ui.group(|ui| {
            ui.label(crate::ui::theme::section_heading(
                "Headless visual QA applicability",
            ));
            if proposal.visual_decision_recorded {
                ui.label("Visual exemption recorded. The approved API scenarios still require a driver run.");
            } else if let Some((hash, reason)) = &proposal.visual_review {
                ui.label(reason);
                if ui.button("Record reviewed visual exemption").clicked() {
                    surface.dispatch(
                        crate::ui::ApplicationCommand::ApproveRuntimeQaApplicability {
                            ticket: ticket.into(),
                            expected_task_revision: proposal.task_revision,
                            proposal_sha256: hash.clone(),
                        },
                    );
                }
            } else if ui.button("Review visual QA applicability").clicked() {
                surface.dispatch(
                    crate::ui::ApplicationCommand::ReviewRuntimeQaApplicability {
                        ticket: ticket.into(),
                    },
                );
            }
        });
    }
    if proposal.prepare_empty_desktop_fixture {
        ui.group(|ui| {
            ui.label(crate::ui::theme::section_heading("Optional empty offline Git fixture"));
            ui.label("Choosing this creates a fresh Runtime QA request. A disposable, network-disabled Linux Desktop QA container will create one empty commit on main at /tmp/koolade-qa-fixture, with a fixed synthetic identity, no remotes, and no user credentials. The reviewed target, build, and review receipt stay bound to the request. Scenario approval remains a separate decision.");
            if ui.button("Prepare fresh request with empty offline repository").clicked() {
                surface.dispatch(crate::ui::ApplicationCommand::PrepareEmptyDesktopQaFixture {
                    ticket: ticket.to_owned(),
                    expected_task_revision: proposal.task_revision,
                });
            }
        });
    }
    ui.group(|ui| {
        ui.label(crate::ui::theme::section_heading("Runtime QA scenarios"));
        if let Some(status) = proposal.synthesis_status.as_deref() {
            ui.colored_label(crate::ui::theme::WARNING, status);
        }
        if proposal.scenarios.is_empty() {
            ui.label("No scenario proposal is available for this QA request. Generate scenarios from the approved criteria and finished build evidence, then review and approve before any QA run.");
            ui.label("Generating sends up to 256 KiB of bounded evidence to the selected QA model: receipt-verified build artifact text, bounded startup ELF metadata (never executable bytes), explicitly linked approved requirement definitions, and validated passing functional test evidence. Functional evidence includes the passing receipt count, safe passing test names, receipt SHA-256 hashes, and approved recipe hashes; large name or hash lists may be explicitly truncated. Raw test logs are not sent. Check build outputs and linked definitions for secrets or personal data first.");
            if proposal.headless_workflow {
                if ui.button("Send approved build evidence and generate scenarios").clicked() {
                    surface.dispatch(crate::ui::ApplicationCommand::GenerateRuntimeQaScenarios { ticket: ticket.to_owned() });
                }
            } else {
                let id = ui.make_persistent_id((ticket, &proposal.qa_run_id, proposal.task_revision, "qa-operator-observations"));
                let mut observations = ui.data(|data| data.get_temp::<String>(id)).unwrap_or_default();
                ui.label(format!("Optional observations for reviewed run {} at task revision {}: describe controls, labels, or coordinates you observed in this build (maximum 4096 bytes). Notes are untrusted and sent only when you explicitly generate.", proposal.qa_run_id, proposal.task_revision));
                ui.text_edit_multiline(&mut observations);
                let valid = observations.len() <= 4096;
                if ui.add_enabled(valid, egui::Button::new("Send reviewed evidence and generate scenarios")).clicked() {
                    surface.dispatch(crate::ui::ApplicationCommand::GenerateRuntimeQaScenariosWithObservations {
                        ticket: ticket.to_owned(),
                        expected_task_revision: proposal.task_revision,
                        qa_run_id: proposal.qa_run_id.clone(),
                        observations: observations.trim().to_owned(),
                    });
                }
                ui.data_mut(|data| data.insert_temp(id, observations));
            }
            return;
        }
        ui.label(format!("Proposal {} · task revision {}", proposal.proposal_sha256.as_deref().unwrap_or("integrity unavailable"), proposal.task_revision));
        if !proposal.supplemental_evidence.is_empty() {
            ui.collapsing("Additional approved requirement evidence", |ui| {
                ui.label("These linked definitions were supplied as untrusted context. They do not change the immutable request or approval gates.");
                for evidence in &proposal.supplemental_evidence { ui.monospace(evidence); }
            });
        }
        if let Some(observations) = proposal.operator_observations.as_deref() {
            ui.collapsing("Operator observations for this reviewed run", |ui| {
                ui.label(format!("Run {} · task revision {} · untrusted context supplied for scenario synthesis", proposal.qa_run_id, proposal.task_revision));
                ui.monospace(observations);
            });
        }
        if proposal.infrastructure_retry {
            ui.label("The previous attempt stopped before a reviewable report was saved. Request revised scenarios for a new run of this reviewed build.");
        } else if proposal.incomplete_report_revision {
            ui.label("The previous production Linux Desktop report is Incomplete. Its report, findings, and dispositions remain preserved; request revised scenarios with explicit feedback to collect the missing evidence. The previous result is neither a pass nor a fail.");
        } else if proposal.stale {
            ui.colored_label(crate::ui::theme::WARNING, "This proposal belongs to an earlier task revision and cannot be approved. Create a fresh Runtime QA request before continuing.");
            return;
        }
        if proposal.qa_correction_available {
            paint_qa_correction(ui, surface, ticket, proposal);
        }
        for (index, scenario) in proposal.scenarios.iter().enumerate() {
            ui.collapsing(format!("Scenario {} · {}", index + 1, scenario.id), |ui| {
                ui.label(format!("Requirements: {}", scenario.requirement_ids.join(", ")));
                for (step_index, step) in scenario.steps.iter().enumerate() {
                    ui.label(format!("{}. {:?} → {}", step_index + 1, step.driver_action, step.expected_state.as_deref().unwrap_or("no state assertion")));
                }
                if scenario.redaction_regions.is_empty() {
                    ui.colored_label(crate::ui::theme::WARNING, "Screenshots from this scenario are unredacted.");
                } else {
                    for (mask_index, region) in scenario.redaction_regions.iter().enumerate() {
                        ui.label(format!("Screenshot redaction {}: x={}, y={}, width={}, height={}", mask_index + 1, region.x, region.y, region.width, region.height));
                    }
                }
                for result in &scenario.expected_results { ui.label(format!("Expected: {result}")); }
            });
        }
        if proposal.approved {
            ui.label(match proposal.approved_execution_target {
                Some(crate::runtime_qa::QaExecutionTargetV1::ComputerUseGuest) => "Approved exact scenarios for Computer QA. A separate Human consent step for this task build and disposable guest is required before launch.",
                _ => "Approved exact proposal for isolated-container Runtime QA. The dispatcher will revalidate it before launch.",
            });
        } else {
            ui.label("This saved proposal is awaiting explicit approval. No QA scenarios will run until you approve it.");
            let Some(proposal_sha256) = proposal.proposal_sha256.clone() else { return; };
            if can_revise { ui.collapsing("Request scenario changes", |ui| {
                let id = ui.make_persistent_id((ticket, &proposal_sha256, "scenario-feedback"));
                let mut feedback = ui.data(|data| data.get_temp::<String>(id)).unwrap_or_default();
                ui.label("What should the revised scenarios exercise?");
                ui.text_edit_multiline(&mut feedback);
                let valid = !feedback.trim().is_empty() && feedback.len() <= 4096;
                if ui.add_enabled(valid, egui::Button::new("Request revised scenarios")).clicked() {
                    surface.dispatch(crate::ui::ApplicationCommand::ReviseRuntimeQaScenarios {
                        ticket: ticket.to_owned(), expected_task_revision: proposal.task_revision,
                        proposal_sha256: proposal_sha256.clone(), feedback: feedback.trim().into(),
                    });
                }
                ui.data_mut(|data| data.insert_temp(id, feedback));
            });
            }
            if proposal.infrastructure_retry || proposal.incomplete_report_revision { return; }
            ui.label("This applies only to an isolated Linux desktop app with one approved startup ELF, no workflow subject, and no target fixture. The request may have no fixture or use the explicitly selected synthetic empty offline Git fixture. No staged bundle is used. Approval stages that receipt-verified ELF offline as container input, up to 384 MiB. An existing higher request budget is honored up to 512 MiB. Only verified size and SHA-256 metadata can be sent to the model, never executable bytes. The separate report and screenshot output evidence limit remains 64 MiB.");
            if ui.button("Approve these exact scenarios in the isolated QA container").clicked() {
                surface.dispatch(crate::ui::ApplicationCommand::ApproveRuntimeQaScenarios {
                    ticket: ticket.to_owned(),
                    expected_task_revision: proposal.task_revision,
                    proposal_sha256: proposal_sha256.clone(),
                });
            }
            if proposal.computer_qa_available {
                ui.colored_label(crate::ui::theme::WARNING, "Computer QA stages only this approved build into a disposable guest with networking disabled. A separate Human consent prompt follows this approval.");
                if ui.button("Approve these exact scenarios for Computer QA").clicked() {
                    surface.dispatch(crate::ui::ApplicationCommand::ApproveRuntimeQaComputerScenarios {
                        ticket: ticket.to_owned(),
                        expected_task_revision: proposal.task_revision,
                        proposal_sha256,
                    });
                }
            }
        }
    });
}

fn paint_qa_correction(
    ui: &mut egui::Ui,
    surface: &mut dyn Surface,
    ticket: &str,
    proposal: &task_detail::RuntimeQaScenarioProposal,
) {
    ui.separator();
    ui.label(crate::ui::theme::section_heading(
        "Correct the blocked implementation",
    ));
    ui.label("Enter the repair direction for the untested or incomplete acceptance evidence. This records your direction as an active task decision and authorizes one revision-bound implementation correction. It does not launch Runtime QA automatically.");
    let id = ui.make_persistent_id((
        ticket,
        &proposal.qa_run_id,
        proposal.task_revision,
        "qa-correction-guidance",
    ));
    let mut guidance = ui
        .data(|data| data.get_temp::<String>(id))
        .unwrap_or_default();
    ui.text_edit_multiline(&mut guidance);
    let valid = !guidance.trim().is_empty()
        && guidance.len() <= crate::core::planning_work::MAX_TASK_DECISION_BYTES;
    if ui
        .add_enabled(
            valid,
            egui::Button::new("Approve correction and resume implementation"),
        )
        .clicked()
        && let Some(proposal_sha256) = proposal.proposal_sha256.clone()
    {
        surface.dispatch(crate::ui::ApplicationCommand::AuthorizeQaCorrection {
            ticket: ticket.to_owned(),
            expected_task_revision: proposal.task_revision,
            qa_run_id: proposal.qa_run_id.clone(),
            proposal_sha256,
            guidance: guidance.trim().to_owned(),
        });
    }
    ui.data_mut(|data| data.insert_temp(id, guidance));
}

fn paint_running_status(ui: &mut egui::Ui) {
    ui.group(|ui| {
        ui.label(crate::ui::theme::section_heading("Runtime QA scenarios"));
        ui.label("Runtime QA is in progress for this approved proposal. Scenario actions are unavailable until this run finishes.");
    });
}
