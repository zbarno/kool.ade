pub(super) fn persist_fixture_batch(
    project: &mut crate::app::session::Project,
    key: &str,
) -> String {
    let document = project
        .task_documents
        .iter()
        .find(|document| document.path == key)
        .expect("fixture task document exists");
    let planning_item_uid = document
        .metadata
        .as_ref()
        .expect("fixture task metadata exists")
        .uid
        .clone();
    let story_path = project
        .state
        .planning_store
        .layout()
        .canonical_path(key)
        .expect("fixture story path is canonical within the planning store");
    let batch_directory = format!("{}/fixture", crate::artifacts::planning_store::paths::TASKS);
    let batch_path = project
        .state
        .planning_store
        .layout()
        .canonical_path(&batch_directory)
        .expect("fixture batch path is canonical within the planning store");
    assert_eq!(story_path.parent(), Some(batch_path.as_path()));
    assert!(story_path.is_file());

    for story in &project.task_documents {
        let path = project
            .state
            .planning_store
            .layout()
            .canonical_path(&story.path)
            .expect("fixture story path is canonical within the planning store");
        let mut original = std::fs::read(&path).unwrap();
        let metadata = story
            .metadata
            .as_ref()
            .expect("fixture task metadata exists");
        let identity = story
            .identity
            .as_ref()
            .expect("fixture story identity exists");
        assert_eq!(metadata.uid, identity.uid);
        if !original.ends_with(b"\n") {
            original.push(b'\n');
        }
        let identity_json = serde_json::to_string(identity).unwrap();
        original.extend_from_slice(
            format!("<!-- koolade-artifact-id:v1 {identity_json} -->\n").as_bytes(),
        );
        let updated = String::from_utf8(original.clone()).unwrap();
        let persisted_identity = crate::domain::ArtifactIdentity::from_markdown(&updated)
            .unwrap()
            .expect("appended fixture artifact identity parses");
        let persisted_metadata = crate::artifacts::task_docs::parse_metadata(&updated)
            .unwrap()
            .expect("original fixture task metadata remains valid");
        assert_eq!(persisted_identity, *identity);
        assert_eq!(persisted_identity.uid, persisted_metadata.uid);
        assert_eq!(persisted_identity.uid, metadata.uid);
        std::fs::write(path, original).unwrap();
    }

    let batch_uid = document
        .identity
        .as_ref()
        .and_then(|identity| identity.parent_uid.clone())
        .expect("fixture story identity is linked to its batch");
    let batch_identity = crate::domain::ArtifactIdentity {
        uid: batch_uid.clone(),
        display_id: format!("BATCH-{}", batch_uid[..8].to_ascii_uppercase()),
        title: "Fixture task batch".into(),
        parent_uid: None,
    };
    std::fs::write(
        batch_path.join("README.md"),
        format!(
            "# Fixture task batch\n\n<!-- koolade-artifact-id:v1 {} -->\n",
            serde_json::to_string(&batch_identity).unwrap()
        ),
    )
    .unwrap();
    project
        .state
        .workflow
        .task_batches
        .push(crate::core::workflow::TaskBatchRef {
            identity: Some(batch_identity),
            feature: "Fixture task batch".into(),
            directory: batch_directory,
            count: project.task_documents.len(),
            created_at_ms: 1,
        });
    crate::artifacts::task_docs::save_workflow(
        &project.state.planning_store,
        &project.state.workflow,
    )
    .unwrap();

    // Integration boundary: saved workflow records, canonical planning paths,
    // and board discovery must preserve task UID binding. Validator-only tests
    // cannot prove persisted workflow data and filesystem discovery agree.
    // No external dependencies; setup uses the existing temporary
    // Git/planning-store fixture.
    let persisted_workflow =
        crate::artifacts::task_docs::load_workflow(&project.state.planning_store).unwrap();
    let persisted_documents =
        crate::artifacts::task_docs::load_board(&project.state.planning_store, &persisted_workflow);
    let persisted_document = persisted_documents
        .iter()
        .find(|document| document.path == key)
        .expect("fresh board load discovers the persisted fixture story");
    assert_eq!(
        persisted_document
            .identity
            .as_ref()
            .map(|identity| identity.uid.as_str()),
        Some(planning_item_uid.as_str())
    );
    assert_eq!(
        persisted_document
            .metadata
            .as_ref()
            .map(|metadata| metadata.uid.as_str()),
        Some(planning_item_uid.as_str())
    );
    planning_item_uid
}
