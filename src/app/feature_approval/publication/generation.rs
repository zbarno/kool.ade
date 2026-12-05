//! Recover a previously consented feature PR when task generation resumes.
use super::{has_pending, pin_is_published, publish::publish_reviewed, reviewed_snapshot};
use crate::app::session::Project;

pub(crate) fn generation_blocker(project: &mut Project, feature_id: &str) -> Option<String> {
    match publication_status(project, feature_id) {
        Ok(None) => None,
        Ok(Some(url)) => Some(format!(
            "Blocked: merge the consented feature documentation PR ({url}) and refresh the published-spec pin before generating tasks."
        )),
        Err(error) => Some(format!("Blocked: {error}")),
    }
}

/// Return the PR URL while the reviewed document is absent from the baseline.
fn publication_status(project: &mut Project, feature_id: &str) -> anyhow::Result<Option<String>> {
    let (_, markdown) = project
        .state
        .active_features
        .iter()
        .find(|(id, _)| id == feature_id)
        .ok_or_else(|| anyhow::anyhow!("the active feature document is unavailable"))?;
    let identity = crate::domain::ArtifactIdentity::from_markdown(markdown)
        .map_err(anyhow::Error::msg)?
        .ok_or_else(|| anyhow::anyhow!("the feature document has no identity"))?;
    if pin_is_published(project, &identity.uid, markdown) {
        return Ok(None);
    }
    let snapshot = reviewed_snapshot(project, feature_id, &identity.uid, markdown)?;
    let store = &project.state.planning_store;
    anyhow::ensure!(
        crate::core::lifecycle::plan_snapshot::has_current_user_confirmation(store, &snapshot)?
            && crate::core::lifecycle::plan_snapshot::has_approved_review(store, &snapshot)?,
        "the current feature snapshot requires confirmation and independent review before publication"
    );
    let (receipt, _) = super::paths(&identity.uid, &snapshot.content_hash);
    anyhow::ensure!(
        has_pending(store, &identity.uid, &snapshot.content_hash) || store.read(&receipt).is_ok(),
        "merge the consented feature documentation PR and refresh the published-spec pin before generating tasks"
    );
    let markdown = markdown.clone();
    publish_reviewed(
        project,
        feature_id,
        &identity.uid,
        &snapshot.content_hash,
        &markdown,
    )
    .map(Some)
}
