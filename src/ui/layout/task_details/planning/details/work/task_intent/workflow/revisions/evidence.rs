//! Historical observations potentially affected by the selected graph change.
use super::*;
use crate::core::executable_workflow::{ChildState, Transition};

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &dyn crate::ui::Surface,
    key: DefinitionKey,
    saved: &StoredDefinition,
    id: egui::Id,
    changes: &diff::Changes,
) -> Result<(), String> {
    let runs = list(ui, id.with("prior-runs"), || {
        surface.workflow_executions(key)
    })?;
    let Some(&first) = runs.first() else {
        ui.label("This version has no recorded execution.");
        return Ok(());
    };
    let picker = id.with("prior-run");
    let mut run = ui
        .data_mut(|d| d.get_temp(picker))
        .filter(|v| runs.contains(v))
        .unwrap_or(first);
    egui::ComboBox::from_id_salt(picker)
        .selected_text(run.to_string())
        .show_ui(ui, |ui| {
            for value in runs {
                ui.selectable_value(&mut run, value, value.to_string());
            }
        });
    ui.data_mut(|d| d.insert_temp(picker, run));
    let events = list(ui, id.with(("prior-events", run)), || {
        surface.workflow_history(key, run).map(Arc::new)
    })?;
    let cache = id.with((saved.graph.digest(), run, events.len()));
    let rows = if let Some(rows) = ui.data_mut(|d| d.get_temp::<Arc<Vec<String>>>(cache)) {
        rows
    } else {
        let view = ExecutionView::replay(&saved.graph, run, &events)?;
        let mut rows = Vec::new();
        for node in &changes.affected_prior_nodes {
            if let Some(outputs) = view.artifacts.get(node) {
                for (field, digest) in outputs {
                    rows.push(format!("{node} · {field} · {digest}"));
                }
            }
            if let Some(digest) = view.expanded_groups.get(node) {
                rows.push(format!("{node} · Task group · {digest}"));
            }
        }
        for ((node, task), child) in &view.child_attempts {
            if changes.affected_prior_nodes.contains(node)
                && let ChildState::Verified(head) = &child.state
            {
                rows.push(format!("{node} · Reviewed child {task} · {head}"));
            }
        }
        for event in events.iter() {
            let approval = match &event.transition {
                Transition::ApprovalRecorded { node, subject, .. }
                | Transition::PlanApprovalRecorded { node, subject, .. } => Some((node, subject)),
                Transition::PublicationAuthorized { node, preview, .. } => Some((node, preview)),
                _ => None,
            };
            if let Some((node, subject)) = approval
                && changes.affected_prior_nodes.contains(node)
            {
                rows.push(format!("{node} · Prior approval · {subject}"));
            }
        }
        let rows = Arc::new(rows);
        ui.data_mut(|d| d.insert_temp(cache, rows.clone()));
        rows
    };
    if rows.is_empty() {
        ui.label("This run has no recorded results or approvals for the affected steps.");
    } else {
        for row in rows.iter() {
            ui.label(row);
        }
    }
    Ok(())
}
