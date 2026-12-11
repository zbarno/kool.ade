pub(super) fn seed_planner_root_git_intent(
    project: &mut crate::app::session::Project,
    feature_uid: &str,
) {
    if !project.planning_work.iter().any(|work| {
        work.parent_uid.is_none()
            && work.kind.starts_task_intent()
            && work.feature_uid.as_deref() == Some(feature_uid)
    }) {
        let feature_id = project
            .state
            .active_features
            .iter()
            .find_map(|(id, markdown)| {
                crate::domain::ArtifactIdentity::from_markdown(markdown)
                    .ok()
                    .flatten()
                    .filter(|identity| identity.uid == feature_uid)
                    .map(|_| id.clone())
            })
            .expect("fixture feature must have a published identifier");
        let mut root = crate::core::planning_work::Work::new(
            "TST-CLAR".into(),
            "Synthetic clarification planning root".into(),
            "Exercise repository-backed Planner evidence".into(),
            String::new(),
        );
        root.feature_id = Some(feature_id);
        root.feature_uid = Some(feature_uid.into());
        root.task_intent_uid = Some(root.uid.clone());
        project.planning_work.push(root);
    }
    let roots = project
        .planning_work
        .iter_mut()
        .filter(|work| {
            work.parent_uid.is_none()
                && work.kind.starts_task_intent()
                && work.feature_uid.as_deref() == Some(feature_uid)
        })
        .collect::<Vec<_>>();
    assert_eq!(roots.len(), 1, "fixture must have one owning Work root");
    let root = roots.into_iter().next().unwrap();
    let output = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&project.state.repo_root)
        .output()
        .unwrap();
    assert!(output.status.success());
    let source_sha = String::from_utf8(output.stdout).unwrap().trim().to_owned();
    let intent = crate::test_support::approved_git_intent("root", "main", &source_sha, "main");
    root.git_intents.insert("root".into(), intent.clone());
    root.git_intent = Some(intent.clone());
    root.source_branch = Some(intent.source_ref.clone());
    root.destination_branch = Some(intent.destination_ref.clone());
    project.save_planning_work().unwrap();
}
