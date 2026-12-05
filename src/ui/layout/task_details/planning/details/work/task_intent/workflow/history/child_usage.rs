use crate::{
    core::executable_workflow::{
        DefinitionKey,
        usage::children::{ChildUsage, History},
    },
    ui::Surface,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &dyn Surface,
    key: DefinitionKey,
    execution: uuid::Uuid,
    id: egui::Id,
) {
    let id = id.with(("child provider usage", key.version, execution));
    egui::CollapsingHeader::new("Child task usage")
        .id_salt(id)
        .show(ui, |ui| {
            type Cache = (Instant, Result<Arc<History>, String>);
            let (at, result) = ui
                .data_mut(|data| data.get_temp::<Cache>(id.with("records")))
                .filter(|(at, _)| at.elapsed() < Duration::from_secs(3))
                .unwrap_or_else(|| {
                    let value = (
                        Instant::now(),
                        surface.workflow_child_usage(key, execution).map(Arc::new),
                    );
                    ui.data_mut(|data| data.insert_temp(id.with("records"), value.clone()));
                    value
                });
            ui.ctx()
                .request_repaint_after(Duration::from_secs(3).saturating_sub(at.elapsed()));
            let history = match result {
                Ok(history) => history,
                Err(reason) => {
                    ui.label(reason);
                    return;
                }
            };
            if history.skipped_project_records > 0 {
                ui.label(format!(
                    "{} project telemetry records could not be read. Coverage may be incomplete.",
                    history.skipped_project_records
                ));
            }
            totals(ui, &history.attempts);
            for child in &history.attempts {
                ui.push_id(child.attempt, |ui| {
                    ui.collapsing(
                        format!(
                            "{} · task {} · attempt {}",
                            child.group, child.task, child.attempt
                        ),
                        |ui| {
                            if child.model_records == 0 {
                                ui.label("No attributable model usage recorded for this attempt.");
                            }
                            let m = &child.metrics;
                            totals(ui, std::slice::from_ref(child));
                            if m.active_implementation_millis > 0 {
                                ui.label(format!(
                                    "Active implementation · {} ms",
                                    m.active_implementation_millis
                                ));
                            }
                            for phase in &m.by_phase {
                                if phase.label != "active_implementation" {
                                    ui.label(format!(
                                        "{} · {} ms",
                                        phase.label, phase.duration_millis
                                    ));
                                }
                            }
                        },
                    );
                });
            }
        });
}

fn totals(ui: &mut egui::Ui, attempts: &[ChildUsage]) {
    let tokens = sum(
        attempts,
        |child| (child.metrics.total_tokens, child.records_without_total),
        |n| n.to_string(),
    );
    let cost = sum(
        attempts,
        |child| {
            (
                child.metrics.estimated_cost_usd_micros,
                child.metrics.unpriced_records,
            )
        },
        super::usage::usd,
    );
    ui.label(format!("Total tokens · {tokens}"));
    ui.label(format!("Estimated API cost · {cost}"));
}

fn sum(
    attempts: &[ChildUsage],
    value: impl Fn(&ChildUsage) -> (Option<u64>, usize),
    format: impl Fn(u128) -> String,
) -> String {
    let mut total = None;
    let mut partial = false;
    for child in attempts {
        let (known, missing) = value(child);
        partial |= child.model_records == 0 || missing != 0 || known.is_none();
        if let Some(n) = known {
            *total.get_or_insert(0) += u128::from(n);
        }
    }
    match total {
        None => "unknown".into(),
        Some(n) if partial => format!("{} known (partial)", format(n)),
        Some(n) => format(n),
    }
}
