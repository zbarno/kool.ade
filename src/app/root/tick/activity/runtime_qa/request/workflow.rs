//! Prepare the native QA request for an independently reviewed workflow aggregate.
use super::*;
use crate::core::executable_workflow::feature::qa::{Assignment, recipes::RecipeEvidence};
use crate::execution::contract::DependencyCacheRefV1;
use crate::runtime_qa::QaWorkflowSubjectV1;

pub(in crate::app::root::tick::activity::runtime_qa) fn prepare(
    assignment: &Assignment,
    evidence: &RecipeEvidence<'_>,
    manifest: &crate::project_runtime::ProjectCapabilityManifestV1,
    target: &AppTargetV1,
    paths: &[String],
    cache_refs: &[(String, DependencyCacheRefV1)],
) -> anyhow::Result<QaRunRequestV1> {
    let id = assignment.task.to_string();
    let subject_digest = evidence.digest()?;
    let (author_run, author_session) = assignment
        .authors
        .first()
        .ok_or_else(|| anyhow::anyhow!("aggregate review has no implementation authors"))?;
    let subject = validated::ReviewedSubject {
        namespace: uuid::Uuid::new_v5(&assignment.operation, subject_digest.as_bytes()),
        revision: manifest.revision,
        task: &id,
        item: &id,
        feature: &assignment.feature,
        head: &assignment.head,
        diff_hash: &assignment.diff_sha256,
        review_hash: &assignment.review_subject,
        plan: &assignment.plan,
        author_run,
        author_session,
        requirement_ids: assignment
            .acceptance_criteria
            .iter()
            .map(|criterion| {
                criterion
                    .split_once(':')
                    .map(|(id, _)| id.to_owned())
                    .ok_or_else(|| {
                        anyhow::anyhow!("approved acceptance criterion is missing its ID")
                    })
            })
            .collect::<anyhow::Result<_>>()?,
        criteria: assignment.acceptance_criteria.clone(),
        workflow: Some(Box::new(QaWorkflowSubjectV1 {
            manifest_revision: manifest.revision,
            assignment_sha256: evidence.assignment.to_owned(),
            artifact_evidence_sha256: subject_digest,
            authors: assignment.authors.clone(),
        })),
    };
    let startup = startup_recipe(manifest, target)?;
    let hash = recipe_sha256(&startup).map_err(anyhow::Error::msg)?;
    let lock = ImageLock::bundled().map_err(|err| anyhow::anyhow!("{}", err.message))?;
    validated::from_subject(
        subject,
        validated::TargetEvidence {
            target,
            startup_recipe_sha256: &hash,
            build: evidence.build,
            artifact_paths: paths,
            dependency_cache_refs: cache_refs,
        },
        &lock,
    )
    .map_err(anyhow::Error::msg)
}

pub(in crate::app::root::tick::activity::runtime_qa) mod current;
fn startup_recipe(
    manifest: &crate::project_runtime::ProjectCapabilityManifestV1,
    target: &AppTargetV1,
) -> anyhow::Result<crate::project_runtime::ExecutionRecipeV1> {
    let recipe = manifest
        .recipes
        .iter()
        .chain(&manifest.user_overrides)
        .find(|r| Some(&r.recipe_id) == target.start_recipe_ref.as_ref())
        .ok_or_else(|| anyhow::anyhow!("approved startup recipe missing"))?;
    let mut startup = recipe.clone();
    startup.working_directory_relative = workspace_target_path(
        &target.project_relative_root,
        &recipe.working_directory_relative,
    )
    .map_err(anyhow::Error::msg)?;
    Ok(startup)
}
