use crate::core::implementation::repository_cache::RepositoryCache;

pub(super) struct StateSpec<'a> {
    pub(super) ticket: &'a str,
    pub(super) ticket_text: &'a str,
    pub(super) uid: &'a str,
    pub(super) repo: &'a std::path::Path,
    pub(super) allocation: &'a str,
    pub(super) source: &'a str,
    pub(super) cache: &'a RepositoryCache,
    pub(super) planning_root: &'a std::path::Path,
    pub(super) workspace_uid: &'a str,
}

pub(super) fn state_json(spec: StateSpec<'_>) -> serde_json::Value {
    let StateSpec {
        ticket,
        ticket_text,
        uid,
        repo,
        allocation,
        source,
        cache,
        planning_root,
        workspace_uid,
    } = spec;
    let project_id =
        crate::core::implementation::task_repository::project_id(planning_root).unwrap();
    serde_json::json!({"ticket": ticket, "task_uid": uid, "ticket_text": ticket_text,
        "branch": format!("koolade/{allocation}"), "source_branch": "main", "destination_branch": "main",
        "source_ref": "main", "source_commit": source, "repository_id": "root", "project_id": project_id,
        "workspace_uid": workspace_uid, "repository_identity": cache.identity, "repository_cache": cache.path,
        "task_repository_allocation_key": allocation, "task_repositories": [repo], "base": "main",
        "base_commit": source, "task_repository": repo, "task_repository_kind": "clone",
        "status": "awaiting_approval", "detail": "", "pr_url": null, "verified_head": null,
        "merged_commit": null, "pr_state": null})
}

pub(super) fn write_task(
    store: &crate::artifacts::planning_store::PlanningStore,
    task: &crate::core::lifecycle::TaskRecord,
    expected_revision: u64,
) -> crate::core::lifecycle::TaskRecord {
    assert_eq!(task.revision, expected_revision);
    let mut next = task.clone();
    next.revision = expected_revision + 1;
    next.validate().expect("fixture lifecycle record is valid");
    let path = format!("state/lifecycle_tasks/{}.json", next.task_uid);
    let wrapper = serde_json::json!({"uid": next.task_uid, "schemaVersion": 1, "createdAtMs": 1, "updatedAtMs": 1, "revision": next.revision, "record": &next});
    store
        .transaction_with_record_revisions(
            &[(path.clone(), serde_json::to_vec(&wrapper).unwrap())],
            &[crate::artifacts::planning_store::RecordRevisionCheck {
                path,
                expected_revision,
            }],
        )
        .unwrap();
    next
}

pub(super) fn save_state(root: &std::path::Path, ticket: &str, value: serde_json::Value) {
    let dir = crate::core::implementation::state_dir(root, ticket).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let mut value = value;
    value
        .as_object_mut()
        .unwrap()
        .insert("schemaVersion".into(), serde_json::json!(2));
    std::fs::write(dir.join("state.json"), serde_json::to_vec(&value).unwrap()).unwrap();
}
