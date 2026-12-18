use super::super::*;

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &mut dyn Surface,
    state: state::Presentation<'_>,
    binding: &crate::ui::task_detail::CorrectivePlanAdoptionBinding,
    checklist: &crate::ui::task_detail::FailedChecklistView,
) {
    ui.separator();
    ui.label(RichText::new("Amend the rejected checklist").strong());
    ui.label(
        "Explicit approval authorizes one changed candidate. The Manager may claim and dispatch it on the next tick; a separate validated claim is required. This does not approve completion, QA, or a pull request.",
    );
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

    let control_id = egui::Id::new((
        "failed_checklist_amendment",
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
                        ui.label(format!("Resolution addition for failed item {}", index + 1));
                        ui.push_id((control_id, item.prior_item_uid.as_str()), |ui| {
                            let response = ui.add(
                                egui::TextEdit::multiline(&mut additions[index])
                                    .desired_width(f32::INFINITY)
                                    .hint_text(format!(
                                        "Resolution addition for failed item {}: append a specific resolution…",
                                        index + 1
                                    )),
                            );
                            additions_changed |= response.changed();
                        });
                    }
                });
            }
        });

    let revised = build_revised_instructions(checklist, &additions).ok();
    if additions_changed
        || !approval_matches_candidate(approved, approved_candidate.as_ref(), revised.as_ref())
    {
        approved = false;
    }
    ui.label("Each failed item needs a specific resolution, exactly one valid require-source-change=src/path.rs marker, and one unique require-new-rust-test=rust_identifier marker. The original require-new-rust-tests requirement is preserved.");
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
            egui::Button::new("Send revised checklist for final independent review")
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

fn valid_binding(checklist: &crate::ui::task_detail::FailedChecklistView) -> bool {
    use std::collections::HashSet;

    let valid_sha = checklist.review_sha256.len() == 64
        && checklist
            .review_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit());
    if uuid::Uuid::parse_str(&checklist.prior_decision_uid).is_err()
        || !valid_sha
        || checklist.items.is_empty()
    {
        return false;
    }
    let mut item_ids = HashSet::new();
    let mut has_failed = false;
    checklist.items.iter().all(|item| {
        let mut item_findings = HashSet::new();
        let valid_item = !item.prior_item_uid.trim().is_empty()
            && uuid::Uuid::parse_str(&item.prior_item_uid).is_ok()
            && item_ids.insert(item.prior_item_uid.as_str())
            && !item.instruction.trim().is_empty()
            && item.finding_ids.iter().all(|finding| {
                !finding.trim().is_empty() && item_findings.insert(finding.as_str())
            });
        has_failed |= !item.finding_ids.is_empty();
        valid_item
    }) && has_failed
}

fn build_revised_instructions(
    checklist: &crate::ui::task_detail::FailedChecklistView,
    additions: &[String],
) -> Result<Vec<String>, &'static str> {
    if !valid_binding(checklist) || additions.len() != checklist.items.len() {
        return Err("invalid failed-checklist binding");
    }
    if !checklist.items[0]
        .instruction
        .split_whitespace()
        .any(|token| token == "require-new-rust-tests")
    {
        return Err("the original first instruction must retain require-new-rust-tests");
    }
    let mut revised = Vec::with_capacity(checklist.items.len());
    let mut marker_text = String::from("require-new-rust-tests repair-checklist");
    for (index, (item, addition)) in checklist.items.iter().zip(additions).enumerate() {
        marker_text.push_str(&format!(" item-{}", index + 1));
        if item.finding_ids.is_empty() {
            revised.push(item.instruction.clone());
        } else {
            let addition = addition.trim();
            if addition.is_empty() {
                return Err("every failed item needs a resolution addition");
            }
            let tokens = addition.split_whitespace().collect::<Vec<_>>();
            let sources = tokens
                .iter()
                .filter_map(|token| token.strip_prefix("require-source-change"))
                .collect::<Vec<_>>();
            let tests = tokens
                .iter()
                .filter(|token| {
                    token.starts_with("require-new-rust-test")
                        && !token.starts_with("require-new-rust-tests")
                })
                .collect::<Vec<_>>();
            let source_path = sources.first().and_then(|source| source.strip_prefix('='));
            if sources.len() != 1 || tests.len() != 1 {
                return Err(
                    "each failed item needs exactly one valid source path and Rust test marker",
                );
            }
            if source_path
                .filter(|path| {
                    crate::core::implementation::repair_checklist::safe_required_source_path(path)
                })
                .is_none()
            {
                return Err("each failed item needs one valid production source path");
            }
            let Some(test_name) = tests[0].strip_prefix("require-new-rust-test=") else {
                return Err("each failed item needs a valid Rust test name");
            };
            if !crate::core::implementation::repair_checklist::rust_identifier(test_name) {
                return Err("each failed item needs a valid Rust test name");
            }
            marker_text.push_str(&format!(" {addition}"));
            revised.push(format!("{} {addition}", item.instruction));
        }
    }
    crate::core::implementation::repair_checklist::preflight_source_change_markers(&marker_text)
        .map_err(|_| "failed-item source-change and test markers are invalid")?;
    crate::core::lifecycle::CorrectivePlanItemV1::direction_text(&revised)
        .map_err(|_| "revised checklist instructions are invalid")?;
    Ok(revised)
}

#[cfg(test)]
mod tests;
