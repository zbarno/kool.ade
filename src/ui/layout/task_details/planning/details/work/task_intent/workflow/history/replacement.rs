use crate::core::executable_workflow::DefinitionKey;

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &mut dyn crate::ui::Surface,
    key: DefinitionKey,
    execution: uuid::Uuid,
    id: egui::Id,
) {
    ui.collapsing("Review workflow revision", |ui| {
        if cfg!(target_os = "linux") {
            paint_request(ui, surface, key, execution, id);
        }
        let proposal = match surface.workflow_revision_preview(key, execution) {
            Ok(Some(proposal)) => proposal,
            Ok(None) => {
                ui.label("No proposed revision is available.");
                return;
            }
            Err(error) => {
                ui.label(error);
                return;
            }
        };
        if let Some(reason) = &proposal.revision_reason {
            ui.strong("Requested change");
            ui.label(reason);
        }
        if proposal.plan_changed {
            ui.label("This revision uses a newly approved plan.");
        }
        if proposal.git_assignment_changed {
            ui.label("This revision changes the approved Git assignment.");
        }
        for (heading, changes) in [
            ("Added", &proposal.changes.added),
            ("Removed", &proposal.changes.removed),
            ("Changed", &proposal.changes.changed),
            ("Moved", &proposal.changes.moved),
            ("New approvals", &proposal.changes.new_approvals),
        ] {
            if !changes.is_empty() {
                ui.strong(heading);
                for change in changes {
                    ui.label(change);
                }
            }
        }
        if let Some((node, digest)) = &proposal.task_graph_reuse {
            ui.label(format!(
                "Task batch reuse from {node} if the replacement verifies the same evidence"
            ))
            .on_hover_text(format!("Prior result SHA-256 {digest}"));
        }
        if !proposal.changes.affected_prior_nodes.is_empty() {
            ui.strong("Prior approvals and evidence to verify again");
            for node in &proposal.changes.affected_prior_nodes {
                ui.label(node);
            }
        }
        super::usage::paint(
            ui,
            surface,
            DefinitionKey {
                version: proposal.version,
                ..key
            },
            proposal.execution,
            id,
        );
        if !cfg!(target_os = "linux") {
            return;
        }
        ui.label(
            "The replacement starts paused. Review any new approvals before dispatching work.",
        );
        let error_id = id.with(("revision-approval-error", execution, &proposal.subject));
        if ui
            .button(format!("Approve workflow version {}", proposal.version))
            .clicked()
        {
            let result = surface.approve_workflow_revision(key, execution, &proposal.subject);
            ui.data_mut(|data| {
                data.remove::<String>(error_id);
                if let Err(error) = result {
                    data.insert_temp(error_id, error);
                }
            });
            ui.ctx().request_repaint();
        }
        if let Some(error) = ui.data_mut(|data| data.get_temp::<String>(error_id)) {
            ui.label(error);
        }
    });
}

fn paint_request(
    ui: &mut egui::Ui,
    surface: &mut dyn crate::ui::Surface,
    key: DefinitionKey,
    execution: uuid::Uuid,
    id: egui::Id,
) {
    let request_id = id.with(("request-revision", execution));
    let mut reason = ui
        .data_mut(|data| data.get_temp::<String>(request_id))
        .unwrap_or_default();
    ui.label("What needs to change?");
    ui.text_edit_multiline(&mut reason);
    let feedback = request_id.with("feedback");
    if ui
        .add_enabled(
            !reason.trim().is_empty(),
            egui::Button::new("Ask Man.ager for a revision"),
        )
        .clicked()
    {
        let message = match surface.request_workflow_revision(key, execution, &reason) {
            Ok(()) => {
                reason.clear();
                "Man.ager is preparing the revision.".into()
            }
            Err(error) => error,
        };
        ui.data_mut(|data| data.insert_temp(feedback, message));
    }
    if ui
        .add_enabled(
            !reason.trim().is_empty(),
            egui::Button::new("Request a replacement plan"),
        )
        .clicked()
    {
        let message = match surface.request_workflow_replan(key, execution, &reason) {
            Ok(()) => {
                reason.clear();
                "Replacement planning started. Implementation remains paused.".into()
            }
            Err(error) => error,
        };
        ui.data_mut(|data| data.insert_temp(feedback, message));
    }
    ui.collapsing("Change branches for the replacement plan", |ui| {
        use crate::ui::layout::new_task::git::branch_picker;
        let Some(repository) = surface
            .repository_git_options()
            .into_iter()
            .find(|repository| repository.id == "root")
        else {
            ui.label("The assigned repository is unavailable.");
            return;
        };
        if let Some(message) = repository.unavailable_reason {
            ui.label(message);
            return;
        }
        let branches = request_id.with("replacement branches");
        let (mut source, mut destination) = ui
            .data_mut(|data| data.get_temp::<(String, String)>(branches))
            .unwrap_or_default();
        branch_picker(
            ui,
            "Replacement source branch",
            &mut source,
            &repository.source_branches,
        );
        branch_picker(
            ui,
            "Replacement destination branch",
            &mut destination,
            &repository.destination_branches,
        );
        let selected = repository.source_branches.contains(&source)
            && repository.destination_branches.contains(&destination);
        if ui
            .add_enabled(
                selected && !reason.trim().is_empty(),
                egui::Button::new("Approve branches and request replacement plan"),
            )
            .clicked()
        {
            let message = match surface.request_workflow_replan_with_branches(
                key,
                execution,
                &reason,
                &source,
                &destination,
            ) {
                Ok(()) => {
                    reason.clear();
                    "Replacement planning started. Implementation remains paused.".into()
                }
                Err(error) => error,
            };
            ui.data_mut(|data| data.insert_temp(feedback, message));
        }
        ui.data_mut(|data| data.insert_temp(branches, (source, destination)));
    });
    ui.data_mut(|data| data.insert_temp(request_id, reason));
    if let Some(message) = ui.data_mut(|data| data.get_temp::<String>(feedback)) {
        ui.label(message);
    }
}
