use super::*;

#[test]
fn dispatch_resolves_a_renamed_ticket_by_its_verified_identity() {
    let uid = id();
    let document = ticket_document("stories/renamed-task.md", &uid);

    let current = select_current_ticket(std::slice::from_ref(&document), &uid).unwrap();

    assert_eq!(current.path, "stories/renamed-task.md");
    assert_ne!(current.path, "stories/original-task.md");
}

#[test]
fn dispatch_rejects_changed_or_ambiguous_ticket_identity() {
    let uid = id();
    let mut changed_metadata = ticket_document("stories/renamed-task.md", &uid);
    changed_metadata.metadata.as_mut().unwrap().uid = id();
    assert!(select_current_ticket(&[changed_metadata], &uid).is_err());

    let mut changed_identity = ticket_document("stories/renamed-task.md", &uid);
    changed_identity.identity.as_mut().unwrap().uid = id();
    assert!(select_current_ticket(&[changed_identity], &uid).is_err());

    let duplicate = ticket_document("stories/duplicate-task.md", &uid);
    assert!(
        select_current_ticket(
            &[ticket_document("stories/renamed-task.md", &uid), duplicate],
            &uid
        )
        .is_err()
    );
}

#[test]
fn dispatch_rejects_state_bound_to_another_uid_or_repository() {
    let uid = id();
    assert!(state_is_bound_to_ticket(
        Some(&uid),
        Some("synthetic-repository"),
        &uid,
        "synthetic-repository"
    ));
    assert!(!state_is_bound_to_ticket(
        Some(&id()),
        Some("synthetic-repository"),
        &uid,
        "synthetic-repository"
    ));
    assert!(!state_is_bound_to_ticket(
        Some(&uid),
        Some("other-repository"),
        &uid,
        "synthetic-repository"
    ));
}

fn ticket_document(path: &str, uid: &str) -> crate::artifacts::task_docs::TaskDocument {
    let batch_uid = id();
    let mut identity = crate::domain::ArtifactIdentity::new("T-1", "Synthetic task");
    identity.uid = uid.to_owned();
    identity.parent_uid = Some(batch_uid);
    let metadata = crate::artifacts::task_docs::TaskMetadata::new(
        &identity,
        "synthetic-repository",
        Vec::new(),
    )
    .unwrap();
    crate::artifacts::task_docs::TaskDocument {
        path: path.to_owned(),
        title: "Synthetic task".into(),
        text: "# Synthetic task\n".into(),
        identity: Some(identity),
        metadata: Some(metadata),
        task_state: None,
        metadata_error: None,
    }
}

fn id() -> String {
    uuid::Uuid::new_v4().hyphenated().to_string()
}

#[path = "dispatch_tests/grant_generations.rs"]
mod grant_generations;
