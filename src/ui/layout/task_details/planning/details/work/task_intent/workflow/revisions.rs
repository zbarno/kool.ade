//! The version browser reads immutable definitions and recorded events only.
mod evidence;
use super::*;
use crate::core::executable_workflow::{ExecutionView, revisions::diff};
use std::{
    num::NonZeroU32,
    time::{Duration, Instant},
};

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &dyn crate::ui::Surface,
    key: DefinitionKey,
    id: egui::Id,
) -> bool {
    egui::CollapsingHeader::new("Version history")
        .id_salt(id.with("versions"))
        .show(ui, |ui| {
            if let Err(error) = browser(ui, surface, key, id.with("version-browser")) {
                ui.label(error);
            }
        })
        .body_returned
        .is_some()
}

fn list<T: Clone + Send + Sync + 'static>(
    ui: &mut egui::Ui,
    id: egui::Id,
    read: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let cached = ui.data_mut(|d| d.get_temp::<(Instant, Result<T, String>)>(id));
    if let Some((when, data)) = cached
        && when.elapsed() < Duration::from_secs(3)
    {
        return data;
    }
    let data = read();
    ui.data_mut(|d| d.insert_temp(id, (Instant::now(), data.clone())));
    data
}

pub(super) fn has_implementation(
    ui: &mut egui::Ui,
    surface: &dyn crate::ui::Surface,
    project: uuid::Uuid,
    task_intent: uuid::Uuid,
) -> bool {
    let id = ui.make_persistent_id(("parked-implementation", project, task_intent));
    let key = DefinitionKey {
        task_intent,
        phase: SourceFile::Implementation,
        version: NonZeroU32::MIN,
    };
    match list(ui, id, || surface.workflow_versions(key)) {
        Ok(versions) => !versions.is_empty(),
        Err(reason) => {
            ui.label(format!("Could not read implementation history: {reason}"));
            false
        }
    }
}

fn definition(
    ui: &mut egui::Ui,
    surface: &dyn crate::ui::Surface,
    key: DefinitionKey,
    id: egui::Id,
) -> Result<Arc<StoredDefinition>, String> {
    let id = id.with(("saved", key.version));
    if let Some(saved) = ui.data_mut(|d| d.get_temp::<Arc<StoredDefinition>>(id)) {
        return Ok(saved);
    }
    let saved = Arc::new(
        surface
            .planned_workflow(key)?
            .ok_or_else(|| "The selected workflow version is unavailable.".to_owned())?,
    );
    ui.data_mut(|d| d.insert_temp(id, saved.clone()));
    Ok(saved)
}

fn select_version(
    ui: &mut egui::Ui,
    id: egui::Id,
    label: &str,
    versions: &[NonZeroU32],
    default: NonZeroU32,
) -> NonZeroU32 {
    let mut value = ui
        .data_mut(|d| d.get_temp(id))
        .filter(|v| versions.contains(v))
        .unwrap_or(default);
    ui.horizontal(|ui| {
        ui.label(label);
        egui::ComboBox::from_id_salt(id)
            .selected_text(value.to_string())
            .show_ui(ui, |ui| {
                for version in versions.iter().rev() {
                    ui.selectable_value(&mut value, *version, version.to_string());
                }
            });
    });
    ui.data_mut(|d| d.insert_temp(id, value));
    value
}

fn browser(
    ui: &mut egui::Ui,
    surface: &dyn crate::ui::Surface,
    key: DefinitionKey,
    id: egui::Id,
) -> Result<(), String> {
    let versions = list(ui, id.with("available"), || surface.workflow_versions(key))?;
    let Some(&latest) = versions.last() else {
        ui.label("No stored versions.");
        return Ok(());
    };
    let version = select_version(
        ui,
        id.with("selected"),
        "Inspect version",
        &versions,
        latest,
    );
    let key = DefinitionKey { version, ..key };
    let saved = definition(ui, surface, key, id)?;
    if let Some(origin) = &saved.origin {
        ui.label(&origin.reason);
    }
    if versions.len() > 1 {
        let earlier = versions.iter().rev().copied().find(|v| *v < version);
        let base = select_version(
            ui,
            id.with(("compare", version)),
            "Compare from version",
            &versions,
            earlier.unwrap_or(version),
        );
        if base != version
            && let Err(error) = comparison(ui, surface, key, id, base, &saved)
        {
            ui.label(format!("Could not compare version {base}: {error}"));
        }
    }
    let id = id.with(version);
    ui.push_id(id.with("artifacts"), |ui| {
        ui.collapsing("Python source", |ui| {
            egui::ScrollArea::both()
                .id_salt("python")
                .max_height(220.)
                .show(ui, |ui| {
                    ui.monospace(saved.python_source());
                });
        });
        ui.collapsing("Compiled workflow (JSON)", |ui| {
            let cache = id.with(("compiled-json", saved.graph.digest()));
            let text = ui
                .data_mut(|d| d.get_temp::<Arc<String>>(cache))
                .unwrap_or_else(|| {
                    let text = Arc::new(
                        saved
                            .graph
                            .canonical_ir()
                            .and_then(|value| serde_json::to_string_pretty(&value))
                            .unwrap_or_else(|e| {
                                format!("Could not display the compiled workflow: {e}")
                            }),
                    );
                    ui.data_mut(|d| d.insert_temp(cache, text.clone()));
                    text
                });
            egui::ScrollArea::both()
                .id_salt("ir")
                .max_height(220.)
                .show(ui, |ui| {
                    ui.monospace(text.as_str());
                });
        });
    });
    let runs = list(ui, id.with("runs"), || surface.workflow_executions(key))?;
    if runs.is_empty() {
        ui.label("No recorded execution for this version.");
        super::render(ui, id, &saved, None);
        return Ok(());
    }
    let mut execution = ui
        .data_mut(|d| d.get_temp(id.with("execution")))
        .filter(|v| runs.contains(v))
        .unwrap_or(runs[0]);
    egui::ComboBox::from_id_salt(id.with("run-picker"))
        .selected_text(execution.to_string())
        .show_ui(ui, |ui| {
            for run in runs {
                ui.selectable_value(&mut execution, run, run.to_string());
            }
        });
    ui.data_mut(|d| d.insert_temp(id.with("execution"), execution));
    let events = list(ui, id.with(("journal", execution)), || {
        surface.workflow_history(key, execution).map(Arc::new)
    })?;
    let cursor = id.with(("cursor", execution));
    let mut end = ui
        .data_mut(|d| d.get_temp::<usize>(cursor))
        .unwrap_or(events.len())
        .min(events.len());
    ui.add(egui::Slider::new(&mut end, 0..=events.len()).text("Recorded event"));
    ui.data_mut(|d| d.insert_temp(cursor, end));
    let view = ExecutionView::replay(&saved.graph, execution, &events[..end])?;
    super::render(ui, id, &saved, Some(&view));
    Ok(())
}

fn comparison(
    ui: &mut egui::Ui,
    surface: &dyn crate::ui::Surface,
    key: DefinitionKey,
    id: egui::Id,
    base: NonZeroU32,
    saved: &StoredDefinition,
) -> Result<(), String> {
    let before = definition(
        ui,
        surface,
        DefinitionKey {
            version: base,
            ..key
        },
        id,
    )?;
    let cache = id.with(("diff", before.graph.digest(), saved.graph.digest()));
    let changes = ui
        .data_mut(|d| d.get_temp::<Arc<diff::Changes>>(cache))
        .unwrap_or_else(|| {
            let changes = Arc::new(diff::compare(&before, saved));
            ui.data_mut(|d| d.insert_temp(cache, changes.clone()));
            changes
        });
    if changes.as_ref() == &diff::Changes::default() {
        ui.label("No node or connection changes.");
    }
    for (label, items) in [
        ("New approval requirement", &changes.new_approvals),
        ("Added", &changes.added),
        ("Removed", &changes.removed),
        ("Changed", &changes.changed),
        ("Moved", &changes.moved),
    ] {
        for item in items {
            ui.label(format!("{label} · {item}"));
        }
    }
    if !changes.affected_prior_nodes.is_empty() {
        ui.collapsing(
            format!("Prior evidence to recheck (version {base})"),
            |ui| {
                if let Err(reason) = evidence::paint(
                    ui,
                    surface,
                    DefinitionKey {
                        version: base,
                        ..key
                    },
                    before.as_ref(),
                    id.with((base, key.version)),
                    &changes,
                ) {
                    ui.label(reason);
                }
            },
        );
    }
    Ok(())
}
