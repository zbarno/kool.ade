use crate::artifacts::planning_store::PlanningStore;
use crate::core::lifecycle::TaskRecord;
use std::path::Path;

#[allow(clippy::too_many_arguments)]
pub(super) fn verify_moved_ticket_and_rejections(
    store: &PlanningStore,
    planning_root: &Path,
    old_ticket: &str,
    moved_ticket: &str,
    current_document: &[u8],
    task: &TaskRecord,
    state_dir: &Path,
) {
    let markdown = std::str::from_utf8(current_document).unwrap();
    let identity = crate::domain::ArtifactIdentity::from_markdown(markdown)
        .unwrap()
        .unwrap();
    let visible_text = crate::artifacts::task_docs::visible_content(markdown);
    std::fs::remove_file(planning_root.join(old_ticket)).unwrap();
    store.atomic_write(moved_ticket, current_document).unwrap();
    assert!(
        crate::core::implementation::failed_checklist_evidence(store, moved_ticket, task).is_ok()
    );

    let mut changed_identity = identity.clone();
    changed_identity.uid = "00000000-0000-4000-8000-000000000099".into();
    let changed_document = document(&changed_identity, &visible_text, "synthetic-repo");
    store.atomic_write(moved_ticket, &changed_document).unwrap();
    assert!(
        crate::core::implementation::failed_checklist_evidence(store, moved_ticket, task).is_err()
    );

    let changed_text = document(
        &identity,
        "# Synthetic task\n\nFeature: F77\nChanged\n",
        "synthetic-repo",
    );
    store.atomic_write(moved_ticket, &changed_text).unwrap();
    assert!(
        crate::core::implementation::failed_checklist_evidence(store, moved_ticket, task).is_err()
    );

    let wrong_repository = document(&identity, &visible_text, "different-repo");
    store.atomic_write(moved_ticket, &wrong_repository).unwrap();
    assert!(
        crate::core::implementation::failed_checklist_evidence(store, moved_ticket, task).is_err()
    );
    store.atomic_write(moved_ticket, current_document).unwrap();

    let duplicate = crate::core::implementation::state_paths::state_dir(
        planning_root,
        "planning/tasks/003-duplicate.md",
    )
    .unwrap();
    std::fs::create_dir_all(&duplicate).unwrap();
    std::fs::copy(state_dir.join("state.json"), duplicate.join("state.json")).unwrap();
    assert!(
        crate::core::implementation::failed_checklist_evidence(store, moved_ticket, task).is_err()
    );
    std::fs::remove_dir_all(duplicate).unwrap();
}

fn document(
    identity: &crate::domain::ArtifactIdentity,
    text: &str,
    repository_id: &str,
) -> Vec<u8> {
    let identity_seed = format!(
        "<!-- koolade-artifact-id:v1 {} -->",
        serde_json::to_string(identity).unwrap()
    );
    let markdown = crate::domain::ArtifactIdentity::preserve_markdown_with_parent(
        text,
        Some(&identity_seed),
        &identity.display_id,
        &identity.title,
        identity.parent_uid.as_deref(),
    )
    .unwrap();
    let metadata =
        crate::artifacts::task_docs::TaskMetadata::new(identity, repository_id, Vec::new())
            .unwrap();
    crate::artifacts::task_docs::embed(&markdown, &metadata)
        .unwrap()
        .into_bytes()
}
