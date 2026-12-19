use super::super::*;
mod evidence_correction;
mod ordinary_amendment;
use ordinary_amendment::{build_revised_instructions, valid_binding};

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &mut dyn Surface,
    state: state::Presentation<'_>,
    binding: &crate::ui::task_detail::CorrectivePlanAdoptionBinding,
    checklist: &crate::ui::task_detail::FailedChecklistView,
) {
    ui.separator();
    let title = if checklist.evidence_correction {
        "Correct rejected checklist evidence"
    } else {
        "Amend the rejected checklist"
    };
    ui.label(RichText::new(title).strong());
    ui.label(if checklist.evidence_correction {
        "A failed item used a direct test alias rejected by the current validator. Explicit approval authorizes one changed candidate, followed by a fresh independent review and all normal verification and QA gates. Rejection is terminal. This does not approve completion or a pull request."
    } else {
        "Explicit approval authorizes one changed candidate. The Manager may claim and dispatch it on the next tick; a separate validated claim is required. This does not approve completion, QA, or a pull request."
    });
    if !valid_binding(checklist) {
        ui.label(
            RichText::new("The checklist review details are invalid; no amendment can be sent.")
                .color(theme::DANGER),
        );
        return;
    }

    ui.monospace(format!("Prior decision: {}", checklist.prior_decision_uid));
    ui.monospace(format!(
        "Review receipt SHA-256: {}",
        checklist.review_sha256
    ));
    if checklist.evidence_correction {
        ui.label("Trusted direct-alias proof from the reviewed source blob:");
        for proof in &checklist.alias_proofs {
            ui.label(format!(
                "Failed item {}: {} in {} (source blob SHA-256 {})",
                usize::from(proof.item_index) + 1,
                proof.test_name,
                proof.changed_path,
                proof.source_blob_sha256
            ));
        }
    }

    let control_id = egui::Id::new((
        if checklist.evidence_correction {
            "failed_checklist_evidence_correction"
        } else {
            "failed_checklist_amendment"
        },
        state.ticket,
        binding.task_uid.as_str(),
        binding.task_revision,
        binding.rejected_head_sha.as_str(),
        binding.rejected_diff_sha256.as_str(),
        binding.rejected_subject_sha256.as_str(),
        binding.rejected_receipt_uid.as_str(),
        checklist,
    ));
    let additions_id = control_id.with("resolution_additions");
    let mut additions = ui
        .ctx()
        .data_mut(|data| data.get_temp::<Vec<String>>(additions_id))
        .unwrap_or_else(|| vec![String::new(); checklist.items.len()]);
    if additions.len() != checklist.items.len() {
        additions = vec![String::new(); checklist.items.len()];
    }
    let approval_id = control_id.with("explicit_amendment_approval");
    let approved_candidate_id = control_id.with("approved_candidate");
    let mut approved = ui
        .ctx()
        .data_mut(|data| data.get_temp::<bool>(approval_id))
        .unwrap_or(false);
    let approved_candidate = ui
        .ctx()
        .data_mut(|data| data.get_temp::<Vec<String>>(approved_candidate_id));

    let mut additions_changed = false;
    egui::ScrollArea::vertical()
        .id_salt(control_id)
        .max_height((ui.available_height() * 0.55).clamp(160.0, 420.0))
        .show(ui, |ui| {
            for (index, item) in checklist.items.iter().enumerate() {
                ui.group(|ui| {
                    ui.label(RichText::new(format!("Prior instruction {}", index + 1)).strong());
                    ui.label(format!("Item identity: {}", item.prior_item_uid));
                    ui.add(egui::Label::new(&item.instruction).wrap());
                    if item.finding_ids.is_empty() {
                        ui.label("Passed in the rejected review; this instruction will be preserved unchanged.");
                    } else {
                        ui.label(format!("Failed review findings: {}", item.finding_ids.join(", ")));
                        let field_label = if checklist.evidence_correction {
                            format!("Complete replacement instructions for failed item {}", index + 1)
                        } else {
                            format!("Resolution addition for failed item {}", index + 1)
                        };
                        ui.label(field_label);
                        ui.push_id((control_id, item.prior_item_uid.as_str()), |ui| {
                            let response = ui.add(
                                egui::TextEdit::multiline(&mut additions[index])
                                    .desired_width(f32::INFINITY)
                                    .hint_text(if checklist.evidence_correction {
                                        "Replace the entire failed instruction; include fresh test, source-change, and test-call markers…".to_owned()
                                    } else {
                                        format!("Resolution addition for failed item {}: append a specific resolution…", index + 1)
                                    }),
                            );
                            additions_changed |= response.changed();
                        });
                    }
                });
            }
        });

    let revised = if checklist.evidence_correction {
        evidence_correction::build_instructions(checklist, &additions)
    } else {
        build_revised_instructions(checklist, &additions)
    }
    .ok();
    if additions_changed
        || !approval_matches_candidate(approved, approved_candidate.as_ref(), revised.as_ref())
    {
        approved = false;
    }
    if checklist.evidence_correction {
        ui.label("Replace every failed instruction in full. Each replacement needs a fresh unique require-new-rust-test=rust_identifier, require-source-change=src/file.rs, and require-test-calls=ident1,ident2. Passed instructions remain identical. The application revalidates the exact rejected head, diff, review, Manager dispositions, task owner and cycle, and approved plan at submission.");
        ui.monospace(format!("Rejected head: {}", binding.rejected_head_sha));
        ui.monospace(format!("Rejected diff: {}", binding.rejected_diff_sha256));
        ui.monospace(format!(
            "Rejected subject: {}",
            binding.rejected_subject_sha256
        ));
        ui.monospace(format!(
            "Rejected review receipt: {}",
            binding.rejected_receipt_uid
        ));
        ui.label(format!(
            "Blocking findings: {}",
            binding.blocking_finding_ids.join(", ")
        ));
        let lifecycle = state.view.lifecycle.as_ref();
        for (label, receipt) in [
            (
                "Latest code review",
                lifecycle.and_then(|view| view.code_review.as_ref()),
            ),
            (
                "Latest Runtime QA",
                lifecycle.and_then(|view| view.runtime_qa.as_ref()),
            ),
            (
                "Latest specification reconciliation",
                lifecycle.and_then(|view| view.spec_reconciliation.as_ref()),
            ),
        ] {
            if let Some(receipt) = receipt {
                ui.label(format!(
                    "{label}: {:?} (receipt {})",
                    receipt.decision, receipt.receipt_uid
                ));
            } else {
                ui.label(format!(
                    "{label}: no persisted receipt is available in this view."
                ));
            }
        }
        ui.label("This changed candidate must pass all normal verification and QA gates and receive a fresh independent review. A later rejection ends this correction path.");
    } else {
        ui.label("Each failed item needs a specific resolution, exactly one valid require-source-change=src/path.rs marker, and one unique require-new-rust-test=rust_identifier marker. The original require-new-rust-tests requirement is preserved.");
    }
    ui.checkbox(
        &mut approved,
        "I explicitly approve this complete revised checklist for one changed candidate.",
    );
    ui.ctx().data_mut(|data| {
        data.insert_temp(additions_id, additions.clone());
        data.insert_temp(approval_id, approved);
        if approved {
            if let Some(revised) = &revised {
                data.insert_temp(approved_candidate_id, revised.clone());
            }
        } else {
            data.remove::<Vec<String>>(approved_candidate_id);
        }
    });

    let enabled = approved && revised.is_some();
    if ui
        .add_enabled(
            enabled,
            egui::Button::new(if checklist.evidence_correction {
                "Submit evidence correction for one changed candidate"
            } else {
                "Send revised checklist for final independent review"
            })
            .fill(theme::BLUE),
        )
        .clicked()
        && let Some(revised) = revised
    {
        let submitted = surface.adopt_corrective_plan(state.ticket, binding, &revised);
        ui.ctx().data_mut(|data| {
            if submitted {
                data.remove::<Vec<String>>(additions_id);
            }
            data.remove::<bool>(approval_id);
            data.remove::<Vec<String>>(approved_candidate_id);
        });
    }
}

fn approval_matches_candidate(
    approved: bool,
    approved_candidate: Option<&Vec<String>>,
    revised: Option<&Vec<String>>,
) -> bool {
    approved && revised.is_some() && approved_candidate == revised
}

#[cfg(test)]
mod tests;
