use crate::ui::{FeaturePublicationRenewal, FeaturePublicationRenewalCacheKey, Surface};

pub(super) fn get(
    ui: &egui::Ui,
    surface: &dyn Surface,
    feature_id: &str,
) -> Option<FeaturePublicationRenewal> {
    let key = surface.feature_publication_renewal_cache_key(feature_id)?;
    let id = egui::Id::new(("feature-publication-renewal-preview", feature_id));
    if let Some((cached_key, preview)) = ui.ctx().data_mut(|data| {
        data.get_temp::<(
            FeaturePublicationRenewalCacheKey,
            Option<FeaturePublicationRenewal>,
        )>(id)
    }) && cached_key == key
    {
        return preview;
    }
    let preview = surface.feature_publication_renewal_preview(feature_id);
    ui.ctx()
        .data_mut(|data| data.insert_temp(id, (key, preview.clone())));
    preview
}

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &mut dyn Surface,
    authorization: FeaturePublicationRenewal,
) {
    let supplemental = authorization.supplemental_receipt_sha256.is_some();
    ui.label(crate::ui::theme::section_heading(if supplemental {
        "Correct published feature index"
    } else {
        "Renew publication consent"
    }));
    if supplemental {
        ui.label(format!("This reconsent updates the corrected document set for {} only. It authorizes the existing PR only; no branch is created and nothing is published.", authorization.supplemental_pull_request_url.as_deref().unwrap_or("the existing pull request")));
        ui.label("The original receipt remains unchanged. Review all three exact documents below; approval records local consent only.");
    } else {
        ui.label("Review the exact documents proposed for the refreshed baseline before renewing consent.");
    }
    ui.label(format!(
        "Baseline commit: {}",
        authorization.baseline.commit_sha
    ));
    ui.label(format!(
        "Feature: {} ({})",
        authorization.feature_id, authorization.feature_uid
    ));
    ui.label(format!(
        "Approved snapshot: {}",
        authorization.snapshot_sha256
    ));
    ui.label(format!(
        "Proposed document digest: {}",
        authorization.proposed_digest
    ));
    for change in &authorization.proposed_changes {
        ui.collapsing(
            format!("{} · {} bytes", change.path, change.content.len()),
            |ui| {
                egui::ScrollArea::both()
                    .max_height(220.0)
                    .show(ui, |ui| ui.monospace(&change.content));
            },
        );
    }
    if ui
        .add_enabled(
            !surface.conversation_busy(),
            egui::Button::new(if supplemental {
                "Approve corrected documents for this PR"
            } else {
                "Renew consent for this baseline"
            }),
        )
        .clicked()
    {
        surface.dispatch(
            crate::ui::ApplicationCommand::RenewFeaturePublicationConsent { authorization },
        );
    }
}
