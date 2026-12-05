use super::{Arc, Duration, Instant};
use crate::core::executable_workflow::DefinitionKey;
use uuid::Uuid;

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &dyn crate::ui::Surface,
    id: egui::Id,
    key: DefinitionKey,
    execution: Uuid,
    node: &str,
    subject: &str,
) {
    let id = id.with(("publication", execution, node, subject));
    let preview_id = id.with("preview");
    let preview = match ui.data(|data| data.get_temp::<Arc<String>>(preview_id)) {
        Some(text) => text,
        None => match surface.workflow_artifact(key, execution, node, subject) {
            Ok(text) => {
                let text = Arc::new(text);
                ui.data_mut(|data| data.insert_temp(preview_id, text.clone()));
                text
            }
            Err(error) => {
                ui.label(error);
                return;
            }
        },
    };
    egui::CollapsingHeader::new("Proposed pull request")
        .id_salt(id)
        .default_open(true)
        .show(ui, |ui| {
            ui.label(preview.as_str());
            type Status = (Instant, Result<(String, bool), String>);
            let interval = Duration::from_secs(5);
            let (checked, status) = ui
                .data(|data| data.get_temp::<Status>(id))
                .filter(|(at, _)| at.elapsed() < interval)
                .unwrap_or_else(|| {
                    let result = (
                        Instant::now(),
                        surface.workflow_publication_readiness(key, execution, subject),
                    );
                    ui.data_mut(|data| data.insert_temp(id, result.clone()));
                    result
                });
            match status {
                Ok((_, true)) => {
                    ui.label("Publication approval recorded.");
                }
                Ok((scope, false)) => {
                    if ui.button("Authorize this pull request").clicked() {
                        match surface
                            .authorize_workflow_publication(key, execution, subject, &scope)
                        {
                            Ok(()) => ui.data_mut(|data| data.remove::<Status>(id)),
                            Err(reason) => ui.data_mut(|data| {
                                data.insert_temp(
                                    id,
                                    (Instant::now(), Err::<(String, bool), _>(reason)),
                                );
                            }),
                        }
                        ui.ctx().request_repaint();
                    }
                }
                Err(reason) => {
                    ui.label(reason);
                }
            }
            ui.ctx()
                .request_repaint_after(interval.saturating_sub(checked.elapsed()));
        });
}
