use crate::ui::{Surface, task_detail};

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &mut dyn Surface,
    ticket: &str,
    view: &task_detail::ViewModel,
) {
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
    ui.group(|ui| {
        ui.label(crate::ui::theme::section_heading("Runtime QA scenarios"));
        if proposal.scenarios.is_empty() {
            ui.label("Scenarios are synthesized from the approved criteria and finished build evidence. Review and approve before any QA run.");
            ui.label("Generating sends up to 256 KiB of receipt-verified build evidence to the selected QA model. Evidence may include approved build text or bounded startup executable metadata; executable bytes are never sent. Check build outputs for secrets or personal data first.");
            if ui.button("Send approved build evidence and generate scenarios").clicked() {
                surface.dispatch(crate::ui::ApplicationCommand::GenerateRuntimeQaScenarios { ticket: ticket.to_owned() });
            }
            return;
        }
        ui.label(format!("Proposal {} · task revision {}", proposal.proposal_sha256.as_deref().unwrap_or("integrity unavailable"), proposal.task_revision));
        if proposal.infrastructure_retry {
            ui.label("The previous run stopped at an infrastructure failure. Request revised scenarios for a new run of this reviewed build.");
        } else if proposal.stale {
            ui.colored_label(crate::ui::theme::WARNING, "This proposal belongs to an earlier task revision and cannot be approved. Create a fresh Runtime QA request before continuing.");
            return;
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
            if proposal.infrastructure_retry { return; }
            ui.label("This applies only to an isolated Linux desktop app with one approved startup ELF and no fixtures or workflow subject. Approval stages that receipt-verified ELF offline as container input, up to 384 MiB. An existing higher request budget is honored up to 512 MiB. Only verified size and SHA-256 metadata can be sent to the model, never executable bytes. The separate report and screenshot output evidence limit remains 64 MiB.");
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
