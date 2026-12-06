use std::path::Path;

use crate::{
    artifacts::{
        planning_store::{PlanningStore, paths::DECISIONS},
        task_docs::slug,
    },
    domain::ArtifactIdentity,
    harness::prompt_catalog::{EvidenceConfidentiality, EvidenceItem, EvidenceOrigin},
};

pub(super) fn for_feature(
    project: &crate::app::session::Project,
    feature_id: &str,
    feature_uid: &str,
    feature: &str,
    workspace_uid: &str,
) -> Option<EvidenceItem> {
    let record = project.state.workflow.plan_comparisons.get(feature_id)?;
    if record.status != crate::core::workflow::PlanComparisonStatus::Adopted {
        return None;
    }
    let selected_plan = record.selected_plan.as_deref()?;
    let selected = record
        .alternatives
        .alternatives
        .iter()
        .find(|alternative| alternative.id == selected_plan)?;
    evidence(
        &project.state.planning_store,
        feature_id,
        feature_uid,
        feature,
        selected_plan,
        &selected.objective,
        workspace_uid,
    )
}

fn evidence(
    store: &PlanningStore,
    feature_id: &str,
    feature_uid: &str,
    feature: &str,
    alternative: &str,
    objective: &str,
    workspace_uid: &str,
) -> Option<EvidenceItem> {
    let mut selected = feature
        .lines()
        .skip_while(|line| *line != "## Selected Plan");
    let title = format!("Adopt Alt {alternative} for {feature_id}");
    let (path, decision) = if selected.next().is_some() {
        let mut section = selected.take_while(|line| !line.starts_with("## "));
        if section.find(|line| line.starts_with("**Alternative:** "))
            != Some(format!("**Alternative:** {alternative}").as_str())
        {
            return None;
        }
        let path = section.find_map(|line| {
            line.strip_prefix("**Decision record:** `")?
                .strip_suffix('`')
        })?;
        (
            path.to_owned(),
            accepted_choice(store, path, feature_uid, &title)?,
        )
    } else {
        // Generated plans can restate the chosen approach without copying the
        // Selected Plan section. Recover only an unambiguous, matching ADR.
        let suffix = format!("-{}.md", slug(&title));
        let expected = format!("**Alt {alternative}: {objective}**");
        let mut choices = store
            .list_files(DECISIONS)
            .ok()?
            .into_iter()
            .filter_map(|file| {
                if !file.name.ends_with(&suffix) {
                    return None;
                }
                let path = format!("{DECISIONS}/{}", file.name);
                let decision = accepted_choice(store, &path, feature_uid, &title)?;
                decision.contains(&expected).then_some((path, decision))
            });
        let choice = choices.next()?;
        if choices.next().is_some() {
            return None;
        }
        choice
    };
    Some(EvidenceItem {
        id: format!("adopted-plan:{feature_uid}"),
        workspace_uid: workspace_uid.to_owned(),
        origin: EvidenceOrigin::Application,
        confidentiality: EvidenceConfidentiality::WorkspacePrivate,
        source: format!("private operator-selected plan decision {path}"),
        content: crate::core::context_build::clip_bytes(&decision, 4096),
    })
}

fn accepted_choice(
    store: &PlanningStore,
    path: &str,
    feature_uid: &str,
    title: &str,
) -> Option<String> {
    let path_parts = Path::new(path);
    if path_parts.parent()? != Path::new(DECISIONS)
        || path_parts.extension()?.to_str()? != "md"
        || !path_parts.file_name()?.to_str()?.starts_with("ADR-")
    {
        return None;
    }
    let bytes = store.read(path).ok()?;
    let decision = std::str::from_utf8(&bytes).ok()?;
    let identity = ArtifactIdentity::from_markdown(decision).ok()??;
    if identity.parent_uid.as_deref() != Some(feature_uid)
        || identity.title != title
        || !decision.lines().any(|line| line == "Status: Accepted")
    {
        return None;
    }
    decision
        .split("\n## Alternatives considered")
        .next()
        .map(str::to_owned)
}

#[cfg(test)]
mod tests;
