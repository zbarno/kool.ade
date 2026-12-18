use super::*;

/// This real controller boundary covers route waiting after exact operator
/// approval. A reducer test cannot prove persisted stage, authorization lookup,
/// and resumed dispatch agree. It uses the synthetic repository and fake
/// provider; the full fixture needs Linux rootless Docker with the locked Python
/// image (about two minutes warm).
pub(super) fn check(
    app: &mut KooladeApp,
    assignment: &feature::Assignment,
    implementation: DefinitionKey,
    execution: Uuid,
) {
    app.task_harness = Some(Box::new(super::super::super::route::Unselected));
    until(app, |stage| {
        matches!(
            stage,
            PlanningStage::AwaitingAuthorRoute {
                phase: SourceFile::Implementation,
                ..
            }
        )
    });
    let (original_binding, original_reason) = {
        let Screen::Connected(project) = &mut app.screen else {
            unreachable!()
        };
        project.planning_work = crate::core::planning_work::load(&assignment.store).unwrap();
        let work = project
            .planning_work
            .iter()
            .find(|work| work.uid == implementation.task_intent.to_string())
            .unwrap();
        let binding = work.planning_workflow.clone().unwrap();
        let PlanningStage::AwaitingAuthorRoute {
            phase: SourceFile::Implementation,
            reason,
        } = &binding.stage
        else {
            panic!("persisted wait must target implementation authoring")
        };
        assert_eq!(work.status, WorkStatus::NeedsAttention);
        assert_eq!(
            work.detail,
            format!("{reason} Workflow generation will resume when the coding tool is available.")
        );
        let original_reason = reason.clone();
        (binding, original_reason)
    };
    assert!(
        !assignment
            .store
            .root
            .join(format!(
                "{}/approved-input.json",
                implementation.directory()
            ))
            .exists(),
        "route blocking happens before implementation authorization is persisted"
    );
    let handoff = feature::implementation_input(&assignment.store, implementation, execution)
        .expect("an implementation route wait preserves approved authorization");
    let approved_snapshot = handoff.snapshot.clone();
    let mut changed_subject = handoff.snapshot;
    let changed_digest = if changed_subject.content_hash == "0".repeat(64) {
        "1".repeat(64)
    } else {
        "0".repeat(64)
    };
    changed_subject.content_hash = changed_digest;
    assert!(!matches!(
        feature::operator_approved(&assignment.store, &changed_subject),
        Ok(true)
    ));

    *app = board_tests::restart_fixture(std::mem::take(app));
    {
        let Screen::Connected(project) = &mut app.screen else {
            unreachable!()
        };
        project.planning_work =
            crate::core::planning_work::load(&project.state.planning_store).unwrap();
        let restored = project
            .planning_work
            .iter()
            .find(|work| work.uid == implementation.task_intent.to_string())
            .unwrap();
        assert_eq!(restored.planning_workflow.as_ref(), Some(&original_binding));
        assert_eq!(restored.status, WorkStatus::NeedsAttention);
        assert_eq!(
            restored.detail,
            format!(
                "{original_reason} Workflow generation will resume when the coding tool is available."
            )
        );
        assert!(matches!(
            &restored.planning_workflow.as_ref().unwrap().stage,
            PlanningStage::AwaitingAuthorRoute {
                phase: SourceFile::Implementation,
                reason,
            } if reason == &original_reason
        ));
    }
    assert_eq!(
        feature::implementation_input(&assignment.store, implementation, execution)
            .unwrap()
            .snapshot,
        approved_snapshot,
        "restart restores the approved implementation snapshot"
    );

    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    let work = project
        .planning_work
        .iter_mut()
        .find(|work| work.uid == implementation.task_intent.to_string())
        .unwrap();
    work.planning_workflow.as_mut().unwrap().stage = PlanningStage::AwaitingAuthorRoute {
        phase: SourceFile::Planning,
        reason: "Choose a coding tool.".into(),
    };
    project.save_planning_work().unwrap();
    assert!(feature::implementation_input(&assignment.store, implementation, execution).is_err());
    let work = project
        .planning_work
        .iter_mut()
        .find(|work| work.uid == implementation.task_intent.to_string())
        .unwrap();
    work.planning_workflow = Some(original_binding);
    project.save_planning_work().unwrap();
}
