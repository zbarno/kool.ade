mod driver;
mod recipes;
pub(super) mod reconciliation;
mod scenarios;
use super::*;
use crate::{
    artifacts::planning_store::PlanningStore, project_runtime::ProjectRuntimeStore, ui::Surface,
};
#[allow(clippy::too_many_arguments)] // Inputs are observed from the same native workflow fixture.
pub(super) fn verify(
    app: &mut KooladeApp,
    store: &PlanningStore,
    code: &std::path::Path,
    key: DefinitionKey,
    execution: Uuid,
    commit: &str,
    review_digest: &str,
    input: &feature::ImplementationInput,
    exercise_retry: bool,
) -> (feature::qa::Assignment, crate::runtime_qa::QaRunRequestV1) {
    let journal = WorkflowJournal::open(store, key, execution).unwrap();
    until(app, |s| *s == PlanningStage::AwaitingRuntimeQa);
    let before = journal.read().unwrap();
    let assignment = feature::qa::prepare(
        store,
        code,
        key,
        execution,
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    assert_eq!(assignment.head, commit);
    assert_eq!(assignment.review_evidence, review_digest);
    assert_eq!(
        assignment.acceptance_criteria,
        input.snapshot.acceptance_criteria
    );
    assert!(!assignment.authors.is_empty());
    let runtime = assignment.runtime_store(store, key).unwrap();
    let manifest = crate::project_runtime::ProjectRuntimeStore::new(&runtime)
        .load_manifest()
        .unwrap()
        .unwrap();
    assert_eq!(manifest.source_sha, commit);
    assert!(
        manifest
            .candidate_targets
            .iter()
            .any(|t| t.project_relative_root == "qa-fixture"
                && t.app_surface == crate::project_runtime::AppSurface::Web)
    );
    assert!(manifest.recipes.is_empty() && manifest.user_overrides.is_empty());
    assert_eq!(before.len(), journal.read().unwrap().len());
    let Transition::RuntimeQaAssigned { node, digest, .. } = &before.last().unwrap().transition
    else {
        panic!("missing observed QA assignment")
    };
    assert!(
        feature::read_presentation(store, key, execution, node, digest)
            .unwrap()
            .contains(commit)
    );
    let reference = format!("workflow-qa/{}/{execution}/{digest}", key.task_intent);
    let Screen::Connected(project) = &app.screen else {
        panic!("expected connected project")
    };
    crate::app::root::runtime_binding::Binding::resolve(project, &reference)
        .expect("the current reviewed assignment must resolve in the native task view");
    let view = app.workflow_runtime_capability(&reference).unwrap();
    assert_eq!(view.source_sha.as_deref(), Some(commit));
    let target = manifest
        .candidate_targets
        .iter()
        .find(|t| t.project_relative_root == "qa-fixture")
        .unwrap();
    let old_project_manifest = ProjectRuntimeStore::new(store).load_manifest().unwrap();
    app.dispatch(crate::ui::ApplicationCommand::TaskDetail(
        crate::ui::task_detail::Command::SelectRuntimeTarget {
            ticket: reference.clone(),
            target_id: target.target_id.clone(),
            expected_manifest_revision: manifest.revision,
        },
    ));
    let selected = ProjectRuntimeStore::new(&runtime)
        .load_manifest()
        .unwrap()
        .unwrap();
    assert_eq!(
        selected.selected_target_id.as_ref(),
        Some(&target.target_id)
    );
    assert!(
        app.workflow_runtime_capability(&format!("{reference}0"))
            .is_none()
    );
    assert_eq!(
        ProjectRuntimeStore::new(store).load_manifest().unwrap(),
        old_project_manifest
    );
    let request = recipes::verify(
        app,
        &runtime,
        &reference,
        &assignment,
        selected.revision,
        exercise_retry,
    );
    (assignment, request)
}
