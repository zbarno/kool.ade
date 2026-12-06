mod child_usage;
mod children;
mod export;
mod publication;
mod replacement;
mod replay_controls;
pub(super) mod usage;
use crate::core::executable_workflow::{
    DefinitionKey, ExecutionView, ObservedEvent, PlanningBinding, PlanningStage, StoredDefinition,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone)]
struct Cached {
    read_at: Instant,
    events: Result<Arc<Vec<ObservedEvent>>, String>,
}

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &mut dyn crate::ui::Surface,
    key: DefinitionKey,
    binding: &PlanningBinding,
    id: egui::Id,
    definition: &StoredDefinition,
) {
    let (_, execution) = binding.phase_run(key.task_intent, key.phase);
    let cache_id = id.with(("history", execution, definition.graph.digest()));
    let cached = ui
        .data_mut(|d| d.get_temp::<Cached>(cache_id))
        .filter(|c| c.read_at.elapsed() < Duration::from_millis(300))
        .unwrap_or_else(|| {
            let cache = Cached {
                read_at: Instant::now(),
                events: surface.workflow_history(key, execution).map(Arc::new),
            };
            ui.data_mut(|d| d.insert_temp(cache_id, cache.clone()));
            cache
        });
    let events = match cached.events {
        Ok(events) => events,
        Err(error) => {
            ui.label(error);
            return;
        }
    };
    let selected = replay_controls::paint(
        ui,
        id.with(("replay", execution, definition.graph.digest())),
        &events,
    );
    let end = selected.unwrap_or(events.len()).min(events.len());
    let allow_actions;
    match ExecutionView::replay(&definition.graph, execution, &events[..end]) {
        Ok(view) => {
            use crate::core::executable_workflow::RunControl;
            match view.control {
                RunControl::Paused => {
                    ui.label("Workflow paused");
                }
                RunControl::Cancelled { .. } => {
                    ui.label("Workflow cancelled");
                }
                RunControl::Superseded {
                    replacement_version,
                } => {
                    ui.label(format!(
                        "Superseded by workflow version {replacement_version}"
                    ));
                }
                RunControl::Running => {}
            }
            if cfg!(target_os = "linux")
                && selected.is_none()
                && key.phase == super::SourceFile::Implementation
                && key.phase == binding.stage.phase()
                && view.control == RunControl::Paused
            {
                if binding.pending_implementation_migration.is_some() {
                    ui.label("The approved workflow revision is being activated.");
                } else {
                    replacement::paint(ui, surface, key, execution, id);
                }
            }
            if cfg!(target_os = "linux")
                && selected.is_none()
                && key.phase == super::SourceFile::Implementation
                && view.control == RunControl::Running
                && view.runtime_qa_retried.is_empty()
                && matches!(
                    binding.stage,
                    crate::core::executable_workflow::PlanningStage::RuntimeQaReported {
                        outcome: crate::runtime_qa::QaOutcome::Incomplete
                            | crate::runtime_qa::QaOutcome::InfrastructureBlocked
                    }
                )
            {
                let feedback = id.with(("workflow QA retry", execution));
                if ui.button("Retry Runtime QA").clicked() {
                    let error = surface.retry_workflow_qa(key, execution).err();
                    ui.data_mut(|data| {
                        data.remove::<String>(feedback);
                        if let Some(error) = error {
                            data.insert_temp(feedback, error);
                        }
                    });
                }
                if let Some(error) = ui.data_mut(|data| data.get_temp::<String>(feedback)) {
                    ui.label(error);
                }
            }
            if cfg!(target_os = "linux")
                && selected.is_none()
                && view.active
                && (key.phase != super::SourceFile::Implementation
                    || binding.pending_planning_run.is_none())
                && key.phase == binding.stage.phase()
                && binding.pending_implementation_migration.is_none()
                && matches!(view.control, RunControl::Running | RunControl::Paused)
                && let Some(last) = events.last()
            {
                let pause = view.control == RunControl::Running;
                if ui
                    .button(if pause {
                        "Pause workflow"
                    } else {
                        "Resume workflow"
                    })
                    .clicked()
                {
                    let result = surface.set_workflow_paused(key, execution, last.sequence, pause);
                    ui.data_mut(|d| {
                        d.remove::<Cached>(cache_id);
                        d.remove::<String>(id.with("control_error"));
                        if let Err(error) = result {
                            d.insert_temp(id.with("control_error"), error);
                        }
                    });
                    ui.ctx().request_repaint();
                    return;
                }
                if let Some(error) = ui.data_mut(|d| d.get_temp::<String>(id.with("control_error")))
                {
                    ui.label(error);
                }
            }
            allow_actions = selected.is_none() && view.active && view.control.allows_dispatch();
            super::render(ui, id, definition, Some(&view));
            if selected.is_none() {
                export::paint(ui, surface, key, execution, &definition.graph, &view);
                usage::paint(ui, surface, key, execution, id);
                if !view.child_attempts.is_empty() {
                    child_usage::paint(ui, surface, key, execution, id);
                }
            }
            let selected_node = ui.data_mut(|d| {
                d.get_temp::<String>(id.with(("selected", definition.graph.digest())))
            });
            if let Some(attempts) = selected_node
                .as_ref()
                .and_then(|node| view.plan_review_attempts.get(node))
            {
                for (index, attempt) in attempts.iter().enumerate() {
                    use crate::harness::prompt_catalog::ReviewOutcomeV1;
                    let verdict = match attempt.outcome {
                        Some(ReviewOutcomeV1::BlockingFindings) => "Changes requested",
                        Some(ReviewOutcomeV1::ReviewUnable) => "Incomplete review",
                        Some(ReviewOutcomeV1::Pass) => "Passed",
                        None => "Verdict detail unavailable",
                    };
                    let label = if attempt.arbitration {
                        "Arbitration"
                    } else {
                        "Review"
                    };
                    ui.collapsing(format!("{label} {} · {verdict}", index + 1), |ui| {
                        ui.label(format!("Plan snapshot {}", attempt.snapshot));
                        ui.label(format!("Review receipt {}", attempt.receipt));
                        ui.label(format!("Reviewer run {}", attempt.reviewer_run));
                        if let Some(digest) = view.plan_remediations.get(&attempt.receipt) {
                            ui.label("Man.ager recorded a disposition for these findings.");
                            ui.monospace(digest);
                            if let Some(receipt) =
                                view.rereview_receipt(attempt.receipt, &attempts[index + 1..])
                            {
                                ui.label(format!(
                                    "Independent review of the revised plan: {receipt}"
                                ));
                            }
                        }
                    });
                }
            }
            if let Some(node) = selected_node.as_deref()
                && let Some(digest) = view.expanded_groups.get(node)
            {
                children::paint(ui, surface, key, execution, node, digest, &view);
            }
            if allow_actions
                && binding.stage.configuring_runtime_qa()
                && let Some(node) = selected_node.as_ref()
                && let Some(assignment) = view
                    .artifacts
                    .get(node)
                    .and_then(|m| m.get("qa_assignment_ref"))
            {
                let reference =
                    format!("workflow-qa/{}/{}/{assignment}", key.task_intent, execution);
                let cache_id = id.with(("runtime-targets", &reference));
                type RuntimeCache = (
                    Instant,
                    Option<crate::ui::task_detail::RuntimeCapabilityView>,
                );
                let (_, runtime) = ui
                    .data_mut(|d| d.get_temp::<RuntimeCache>(cache_id))
                    .filter(|(at, _)| at.elapsed() < Duration::from_secs(1))
                    .unwrap_or_else(|| {
                        let value = (
                            Instant::now(),
                            surface.workflow_runtime_capability(&reference),
                        );
                        ui.data_mut(|d| d.insert_temp(cache_id, value.clone()));
                        value
                    });
                if let Some(runtime) = runtime {
                    crate::ui::layout::task_details::details::runtime_capability::paint_runtime(
                        ui, surface, &reference, &runtime,
                    );
                }
            }
            if allow_actions
                && binding.stage
                    == crate::core::executable_workflow::PlanningStage::RuntimeQaArtifactsReady
                && selected_node
                    .as_ref()
                    .and_then(|node| view.artifacts.get(node))
                    .is_some_and(|fields| fields.contains_key("runtime_request_ref"))
            {
                type ScenarioCache = (
                    Instant,
                    Option<(String, crate::ui::task_detail::RuntimeQaScenarioProposal)>,
                );
                let cache_id = id.with(("runtime-scenarios", execution));
                let (_, proposal) = ui
                    .data_mut(|d| d.get_temp::<ScenarioCache>(cache_id))
                    .filter(|(at, _)| at.elapsed() < Duration::from_secs(1))
                    .unwrap_or_else(|| {
                        let value = (
                            Instant::now(),
                            surface.workflow_scenario_proposal(key.task_intent, execution),
                        );
                        ui.data_mut(|d| d.insert_temp(cache_id, value.clone()));
                        value
                    });
                if let Some((ticket, proposal)) = proposal {
                    crate::ui::layout::task_details::details::runtime_qa_scenarios::paint_proposal(
                        ui, surface, &ticket, &proposal, false,
                    );
                }
            }
            if allow_actions
                && let PlanningStage::AwaitingPublication { subject }
                | PlanningStage::PublicationPending { subject, .. } = &binding.stage
                && let Some((node, _)) = view
                    .waiting_for
                    .iter()
                    .find(|(_, waiting)| *waiting == subject)
            {
                publication::paint(ui, surface, id, key, execution, node, subject);
            }
            if selected.is_none() {
                match &binding.stage {
                    PlanningStage::PullRequestOpened { url }
                        if key.phase
                            == crate::core::executable_workflow::SourceFile::Implementation =>
                    {
                        ui.hyperlink_to("Open pull request", url);
                    }
                    PlanningStage::PublicationPending { reason, .. }
                        if key.phase
                            == crate::core::executable_workflow::SourceFile::Implementation =>
                    {
                        ui.label(reason);
                    }
                    _ => {}
                }
            }
            if let Some(node) = selected_node
                && let Some(digest) = view.artifacts.get(&node).and_then(|fields| {
                    fields
                        .get("pull_request_ref")
                        .or_else(|| fields.get("publication_input"))
                        .or_else(|| fields.get("result_ref"))
                        .or_else(|| fields.get("spec_findings_ref"))
                        .or_else(|| fields.get("artifact_ref"))
                        .or_else(|| fields.get("evidence_ref"))
                        .or_else(|| fields.get("qa_findings_ref"))
                        .or_else(|| fields.get("runtime_artifacts_ref"))
                        .or_else(|| fields.get("qa_assignment_ref"))
                        .or_else(|| fields.get("workspace_ref"))
                        .or_else(|| fields.get("task_graph_ref"))
                        .or_else(|| fields.get("merged_work_ref"))
                        .or_else(|| fields.get("validated_work_ref"))
                        .or_else(|| fields.get("failed_validation_ref"))
                        .or_else(|| fields.get("unknown_validation_ref"))
                        .or_else(|| fields.get("review_findings_ref"))
                })
            {
                egui::CollapsingHeader::new("Recorded output")
                    .id_salt((id, execution, &node, digest))
                    .show(ui, |ui| {
                        let cache = id.with(("artifact", execution, &node, digest));
                        let text = ui
                            .data_mut(|d| d.get_temp::<Arc<String>>(cache))
                            .unwrap_or_else(|| {
                                let text = Arc::new(
                                    surface
                                        .workflow_artifact(key, execution, &node, digest)
                                        .unwrap_or_else(|e| {
                                            format!("Could not load the output: {e}")
                                        }),
                                );
                                ui.data_mut(|d| d.insert_temp(cache, text.clone()));
                                text
                            });
                        ui.label(text.as_str());
                    });
            }
        }
        Err(error) => {
            ui.label(error);
            return;
        }
    }
    if allow_actions && let PlanningStage::AwaitingPlanApproval { node, subject } = &binding.stage {
        let cache = id.with(("reviewed-plan", execution, subject));
        let plan = ui.data_mut(|d| d.get_temp::<Arc<String>>(cache));
        let plan = match plan {
            Some(plan) => plan,
            None => match surface.reviewed_workflow_plan(key, execution, subject) {
                Ok(text) => {
                    let text = Arc::new(text);
                    ui.data_mut(|d| d.insert_temp(cache, text.clone()));
                    text
                }
                Err(error) => {
                    ui.label(error);
                    return;
                }
            },
        };
        ui.collapsing("Reviewed implementation plan", |ui| {
            ui.label(plan.as_str());
        });
        if ui.button("Approve implementation plan").clicked() {
            match surface.approve_workflow_plan(key, execution, node, subject) {
                Ok(()) => ui.data_mut(|d| {
                    d.remove::<Cached>(cache_id);
                    d.remove::<String>(id.with("approval_error"));
                }),
                Err(error) => {
                    ui.data_mut(|d| d.insert_temp(id.with("approval_error"), error));
                }
            }
        }
        if let Some(error) = ui.data_mut(|d| d.get_temp::<String>(id.with("approval_error"))) {
            ui.label(error);
        }
    }
    if allow_actions && let PlanningStage::Review { subject } = &binding.stage {
        ui.label("Discovery finished using the fixture. No repository commands were requested.");
        ui.monospace(subject);
        if ui.button("Approve discovery report").clicked() {
            let result = surface.approve_discovery_report(key, execution, subject);
            ui.data_mut(|d| {
                d.remove::<Cached>(cache_id);
                if let Err(error) = result {
                    d.insert_temp(id.with("approval_error"), error);
                } else {
                    d.remove::<String>(id.with("approval_error"));
                }
            });
        }
        if let Some(error) = ui.data_mut(|d| d.get_temp::<String>(id.with("approval_error"))) {
            ui.label(error);
        }
    }
}
