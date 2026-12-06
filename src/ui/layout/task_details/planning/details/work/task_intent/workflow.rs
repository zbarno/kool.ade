use crate::core::executable_workflow::{
    DefinitionKey, EdgeType, NodeType, PlannedGraph, SourceFile, StoredDefinition,
};
use std::{collections::BTreeMap, sync::Arc};

mod history;
mod node_status;
mod review_loop;
mod revisions;
mod validation_loop;

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &mut dyn crate::ui::Surface,
    work: &crate::core::planning_work::Work,
    cancelled: bool,
) {
    let uid = work.uid.as_str();
    let (Some(project), Ok(task_intent)) =
        (surface.workflow_project_id(), uuid::Uuid::parse_str(uid))
    else {
        return;
    };
    paint_phase(
        ui,
        surface,
        work,
        project,
        task_intent,
        SourceFile::Planning,
        cancelled,
    );
    let replanning = work.planning_workflow.as_ref().filter(|binding| {
        binding.pending_planning_run.is_some() && binding.approved_planning_run.is_some()
    });
    if !cancelled
        && cfg!(target_os = "linux")
        && let Some(binding) = replanning
        && binding.pending_implementation_migration.is_none()
    {
        let id = ui.id().with(("discard-replacement-plan", task_intent));
        if ui.button("Discard replacement plan").clicked() {
            let (key, execution) = binding.phase_run(task_intent, SourceFile::Implementation);
            let result = surface.discard_workflow_replan(key, execution);
            ui.data_mut(|data| {
                data.remove::<String>(id);
                if let Err(error) = result {
                    data.insert_temp(id, error);
                }
            });
        }
        if let Some(error) = ui.data_mut(|data| data.get_temp::<String>(id)) {
            ui.label(error);
        }
    }
    let show_implementation =
        replanning.is_some()
            || work.planning_workflow.as_ref().is_some_and(|b| {
                matches!(
            b.stage,
            crate::core::executable_workflow::PlanningStage::ImplementationPlanned
                | crate::core::executable_workflow::PlanningStage::WorkspacePrepared
                | crate::core::executable_workflow::PlanningStage::Decomposing
                | crate::core::executable_workflow::PlanningStage::TasksGenerated
                | crate::core::executable_workflow::PlanningStage::ImplementingTasks
                | crate::core::executable_workflow::PlanningStage::WorkIntegrated
                | crate::core::executable_workflow::PlanningStage::WorkValidated
                | crate::core::executable_workflow::PlanningStage::WorkReviewed
                | crate::core::executable_workflow::PlanningStage::RuntimeQaRecipeAttention { .. }
                | crate::core::executable_workflow::PlanningStage::PullRequestOpened { .. }
                | crate::core::executable_workflow::PlanningStage::PublicationPending { .. }
                | crate::core::executable_workflow::PlanningStage::AwaitingPublication { .. }
                | crate::core::executable_workflow::PlanningStage::SpecificationReconciled
                | crate::core::executable_workflow::PlanningStage::AwaitingChildCompletion { .. }
                | crate::core::executable_workflow::PlanningStage::SpecificationFindings { .. }
                | crate::core::executable_workflow::PlanningStage::RuntimeQaReported { .. }
                | crate::core::executable_workflow::PlanningStage::RuntimeQaArtifactsReady
                | crate::core::executable_workflow::PlanningStage::AwaitingRuntimeQa
                | crate::core::executable_workflow::PlanningStage::ReviewFindings
                | crate::core::executable_workflow::PlanningStage::AwaitingRepairRoute { .. }
                | crate::core::executable_workflow::PlanningStage::ValidationRepairPending
                | crate::core::executable_workflow::PlanningStage::ValidationFailed
        )
            });
    let parked = work.planning_workflow.as_ref().is_some_and(|binding| {
        binding.stage == crate::core::executable_workflow::PlanningStage::NeedsAttention
    });
    let has_history = (parked || cancelled)
        && !show_implementation
        && revisions::has_implementation(ui, surface, project, task_intent);
    if show_implementation || has_history {
        paint_phase(
            ui,
            surface,
            work,
            project,
            task_intent,
            SourceFile::Implementation,
            cancelled,
        );
    }
}

fn paint_phase(
    ui: &mut egui::Ui,
    surface: &mut dyn crate::ui::Surface,
    work: &crate::core::planning_work::Work,
    project: uuid::Uuid,
    task_intent: uuid::Uuid,
    phase: SourceFile,
    cancelled: bool,
) {
    let (title, file) = match phase {
        SourceFile::Planning => ("Planning workflow", "planning.py"),
        SourceFile::Implementation => ("Implementation workflow", "implementation.py"),
    };
    let id = ui.make_persistent_id((file, project, task_intent));
    egui::CollapsingHeader::new(title)
        .default_open(work.planning_workflow.is_some())
        .id_salt(id)
        .show(ui, |ui| {
            type Loaded = Result<Option<Arc<StoredDefinition>>, String>;
            let run = work
                .planning_workflow
                .as_ref()
                .map(|binding| binding.phase_run(task_intent, phase));
            let key = run.map(|(key, _)| key).unwrap_or(DefinitionKey {
                task_intent,
                phase,
                version: std::num::NonZeroU32::MIN,
            });
            let history_open = revisions::paint(ui, surface, key, id);
            if cancelled {
                return;
            }
            let cache_id = id.with(("definition", format!("{:?}", work.planning_workflow)));
            let cached = ui.data_mut(|data| data.get_temp::<Loaded>(cache_id));
            let loaded = cached.unwrap_or_else(|| {
                let result = surface
                    .planned_workflow(key)
                    .map(|graph| graph.map(Arc::new));
                ui.data_mut(|data| data.insert_temp(cache_id, result.clone()));
                result
            });
            match loaded {
                Ok(Some(definition)) => {
                    if history_open {
                        ui.strong(format!("Task workflow · Version {}", key.version));
                    }
                    if let Some(binding) = &work.planning_workflow {
                        history::paint(ui, surface, key, binding, id, &definition);
                    } else {
                        render(ui, id, &definition, None);
                    }
                }
                missing => {
                    if let Some((_, execution)) = run {
                        history::usage::paint(ui, surface, key, execution, id);
                    }
                    match missing {
                        Err(error) => {
                            ui.label(format!("Could not load the workflow: {error}"));
                        }
                        _ => {
                            ui.label(format!(
                                "No {file} graph has been recorded for this request."
                            ));
                        }
                    }
                    if ui.button("Refresh workflow").clicked() {
                        ui.data_mut(|data| data.remove::<Loaded>(cache_id));
                    }
                }
            }
        });
}

fn placement(graph: &PlannedGraph) -> BTreeMap<&str, (usize, usize)> {
    let mut rows = BTreeMap::<usize, usize>::new();
    graph
        .levels()
        .iter()
        .map(|(key, &level)| {
            let row = rows.entry(level).or_default();
            let position = (level, *row);
            *row += 1;
            (key.as_str(), position)
        })
        .collect()
}

fn render(
    ui: &mut egui::Ui,
    id: egui::Id,
    definition: &StoredDefinition,
    view: Option<&crate::core::executable_workflow::ExecutionView>,
) {
    let graph = &definition.graph;
    let positions = placement(graph);
    let has_repair = graph
        .nodes()
        .iter()
        .any(|node| node.node_type == NodeType::RepairLoop);
    let pitch = egui::vec2(185., if has_repair { 102. } else { 68. });
    let size = egui::vec2(152., 50.);
    let columns = positions
        .values()
        .map(|(column, _)| *column)
        .max()
        .unwrap_or(0)
        + 1;
    let rows = positions.values().map(|(_, row)| *row).max().unwrap_or(0) + 1;
    let selected_id = id.with(("selected", graph.digest()));
    let mut selected = ui.data_mut(|data| data.get_temp::<String>(selected_id));
    egui::ScrollArea::both()
        .id_salt(id.with("graph"))
        .max_height(320.)
        .show(ui, |ui| {
            let (canvas, _) = ui.allocate_exact_size(
                egui::vec2(columns as f32 * pitch.x, rows as f32 * pitch.y),
                egui::Sense::hover(),
            );
            let rect = |node: &str| {
                let (column, row) = positions[node];
                egui::Rect::from_min_size(
                    canvas.min + egui::vec2(column as f32 * pitch.x, row as f32 * pitch.y),
                    size,
                )
            };
            for edge in graph.edges() {
                let start = rect(&edge.from).right_center();
                let end = rect(&edge.to).left_center();
                ui.painter().arrow(
                    start,
                    end - start,
                    if view.is_some_and(|v| v.traversed.contains(&edge.edge_id)) {
                        egui::Stroke::new(3., ui.visuals().selection.stroke.color)
                    } else {
                        ui.visuals().widgets.noninteractive.fg_stroke
                    },
                );
            }
            for node in graph.nodes() {
                if node.node_type == NodeType::RepairLoop {
                    validation_loop::paint(
                        ui,
                        id.with((&node.node_id, graph.digest())),
                        rect(&node.node_id),
                        node,
                        view,
                    );
                }
                let kind = match node.node_type {
                    NodeType::Activity => "Activity",
                    NodeType::Agent => "Agent",
                    NodeType::Approval => "Approval",
                    NodeType::Complete => "Complete",
                    NodeType::TaskGroup => "Task group",
                    NodeType::ReviewLoop => "Review loop",
                    NodeType::RepairLoop => "Repair loop",
                };
                let button = egui::Button::new(
                    view.map(|v| {
                        format!(
                            "{kind} · {:?}\n{}",
                            node_status::displayed(v, node),
                            node.display_name
                        )
                    })
                    .unwrap_or_else(|| format!("{kind}\n{}", node.display_name)),
                )
                .selected(selected.as_ref() == Some(&node.node_id));
                if ui.put(rect(&node.node_id), button).clicked() {
                    selected = Some(node.node_id.clone());
                    ui.data_mut(|data| data.insert_temp(selected_id, node.node_id.clone()));
                }
            }
        });
    if let Some(node) = graph
        .nodes()
        .iter()
        .find(|node| Some(&node.node_id) == selected.as_ref())
    {
        ui.strong(&node.display_name);
        if view.is_some_and(|view| node_status::awaiting_task_generation(view, node)) {
            ui.label(node_status::TASK_GENERATION_WAIT);
        }
        for edge in graph.edges().iter().filter(|edge| edge.to == node.node_id) {
            let label = match edge.edge_type {
                EdgeType::Approval => "Requires approval from",
                EdgeType::Join => "Waits for completion of",
                _ => continue,
            };
            if let Some(parent) = graph
                .nodes()
                .iter()
                .find(|parent| parent.node_id == edge.from)
            {
                ui.label(format!("{label} {}", parent.display_name));
            }
        }
        if node.node_type == NodeType::ReviewLoop {
            let observed = view.is_some_and(|v| {
                v.plan_review_attempts
                    .get(&node.node_id)
                    .is_some_and(|attempts| {
                        attempts
                            .iter()
                            .any(|attempt| v.plan_remediations.contains_key(&attempt.receipt))
                    })
            });
            let rereviewed = view.is_some_and(|view| {
                view.plan_review_attempts
                    .get(&node.node_id)
                    .is_some_and(|attempts| {
                        attempts.iter().enumerate().any(|(index, source)| {
                            view.rereview_receipt(source.receipt, &attempts[index + 1..])
                                .is_some()
                        })
                    })
            });
            review_loop::paint(ui, node, observed, rereviewed);
        }
        if let Some(artifacts) = view.and_then(|v| v.artifacts.get(&node.node_id)) {
            for (name, digest) in artifacts {
                ui.label(format!("Recorded {name}"));
                ui.monospace(digest);
            }
        }
        ui.label(format!(
            "{} · lines {}–{}",
            match node.span.file {
                SourceFile::Planning => "planning.py",
                SourceFile::Implementation => "implementation.py",
            },
            node.span.start.line,
            node.span.end.line
        ));
        if let Some(source) = definition.source().excerpt(&node.span) {
            ui.monospace(source);
        }
    }
}

#[cfg(test)]
mod tests;
