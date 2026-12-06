use crate::{
    core::implementation::issue_source::GitHubIssueSource,
    ui::{IssueFetch, Surface},
};
use std::{
    sync::{Arc, Mutex, mpsc::TryRecvError},
    time::Duration,
};

#[derive(Clone, Default)]
pub(super) struct IssueDraft {
    reference: String,
    pending: Option<Arc<Mutex<IssueFetch>>>,
    source: Option<GitHubIssueSource>,
    error: Option<String>,
}

impl IssueDraft {
    pub(super) fn source(&self) -> Option<&GitHubIssueSource> {
        self.source.as_ref()
    }

    pub(super) fn ready(&self) -> bool {
        self.reference.trim().is_empty() || self.source.is_some()
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.pending else {
            return;
        };
        let result = pending
            .lock()
            .map_or(Err(TryRecvError::Disconnected), |receiver| {
                receiver.try_recv()
            });
        match result {
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            Ok(Ok(source)) => self.source = Some(source),
            Ok(Err(error)) => self.error = Some(error),
            Err(TryRecvError::Disconnected) => self.error = Some("GitHub lookup stopped.".into()),
        }
        self.pending = None;
    }

    pub(super) fn paint(&mut self, ui: &mut egui::Ui, surface: &dyn Surface) {
        ui.collapsing("GitHub issue (optional)", |ui| {
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut self.reference)
                            .hint_text("Issue number or URL"),
                    )
                    .changed()
                {
                    self.pending = None;
                    self.source = None;
                    self.error = None;
                    ui.ctx().request_repaint();
                }
                if ui
                    .add_enabled(
                        self.pending.is_none() && !self.reference.trim().is_empty(),
                        egui::Button::new("Fetch issue"),
                    )
                    .clicked()
                {
                    self.source = None;
                    self.error = None;
                    match surface.fetch_github_issue(self.reference.trim().to_owned()) {
                        Ok(pending) => self.pending = Some(Arc::new(Mutex::new(pending))),
                        Err(error) => self.error = Some(error),
                    }
                    ui.ctx().request_repaint();
                }
            });
            if self.pending.is_some() {
                ui.label("Reading issue from the primary repository…");
            }
            if let Some(error) = &self.error {
                ui.label(error);
            }
            if let Some(source) = &self.source {
                ui.label(format!("#{} · {}", source.issue.number, source.issue.title));
                ui.label(&source.issue.url);
                egui::ScrollArea::vertical()
                    .max_height(120.0)
                    .show(ui, |ui| {
                        ui.label(&source.issue.body);
                    });
            }
        });
    }
}
