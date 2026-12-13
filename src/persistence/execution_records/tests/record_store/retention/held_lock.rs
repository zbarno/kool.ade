use super::*;

#[test]
fn retention_does_not_prune_a_task_while_its_task_lock_is_held() {
    let root = std::env::temp_dir().join(format!(
        "koolade-execution-retention-task-lock-{}",
        uuid::Uuid::new_v4()
    ));
    let _home = crate::test_support::KooladeHomeGuard::set(&root);
    let owner = owner_instance_id().unwrap();
    let mut completed = record();
    completed.owner_instance_id = owner.clone();
    completed.ended_at_unix_ms = Some(completed.updated_at_unix_ms);
    completed.state = ExecutionRecordStateV1::Succeeded;
    completed.cleanup = ExecutionCleanupStateV1::Complete;
    save(&completed).unwrap();
    let task_lock = try_task_lock(&completed.task_id).unwrap().unwrap();

    assert!(
        super::super::super::super::retention::prune_completed_with_limits(
            &root.join("executions"),
            0,
            u64::MAX,
            &owner,
            None,
        )
        .is_err()
    );
    assert!(
        load(&completed.task_id, &completed.execution_id)
            .unwrap()
            .is_some()
    );
    drop(task_lock);
    super::super::super::super::retention::prune_completed_with_limits(
        &root.join("executions"),
        0,
        u64::MAX,
        &owner,
        None,
    )
    .unwrap();
    assert!(
        load(&completed.task_id, &completed.execution_id)
            .unwrap()
            .is_none()
    );
    let _ = fs::remove_dir_all(root);
}

/// Production-boundary regression: a caller's actual matching task lock permits pruning
/// same-task history; unrelated task locks and the protected newest record remain fenced.
/// This needs filesystem locks and private temporary state, but no Docker or network services.
#[test]
fn held_matching_task_lock_allows_oldest_history_pruning_with_other_lock_and_protection() {
    let root = std::env::temp_dir().join(format!(
        "koolade-execution-retention-held-lock-{}",
        uuid::Uuid::new_v4()
    ));
    let _home = crate::test_support::KooladeHomeGuard::set(&root);
    let owner = owner_instance_id().unwrap();
    let task_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let competing_task = uuid::Uuid::new_v4().hyphenated().to_string();
    let mut paths = Vec::new();
    for updated_at in [10, 20, 30] {
        let mut completed = record();
        completed.task_id = task_id.clone();
        completed.owner_instance_id = owner.clone();
        completed.updated_at_unix_ms = updated_at;
        completed.started_at_unix_ms = updated_at;
        completed.ended_at_unix_ms = Some(updated_at);
        completed.state = ExecutionRecordStateV1::Succeeded;
        completed.cleanup = ExecutionCleanupStateV1::Complete;
        let path = root
            .join("executions")
            .join(&task_id)
            .join(format!("{}.json", completed.execution_id));
        save_at(&root, &completed).unwrap();
        paths.push(path);
    }
    let mut competing = record();
    competing.task_id = competing_task.clone();
    competing.owner_instance_id = owner.clone();
    competing.started_at_unix_ms = 1;
    competing.updated_at_unix_ms = 1;
    competing.ended_at_unix_ms = Some(1);
    competing.state = ExecutionRecordStateV1::Succeeded;
    competing.cleanup = ExecutionCleanupStateV1::Complete;
    save_at(&root, &competing).unwrap();

    let held = super::super::super::super::try_task_guard(&task_id)
        .unwrap()
        .unwrap();
    let _competing_lock = try_task_lock(&competing_task).unwrap().unwrap();
    let protected_execution = paths[2]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .trim_end_matches(".json")
        .to_owned();
    super::super::super::super::retention::prune_completed_with_limits_and_held_task(
        &root.join("executions"),
        3,
        u64::MAX,
        &owner,
        Some((&task_id, &protected_execution)),
        Some(&held),
    )
    .unwrap();

    assert!(!paths[0].exists());
    assert!(paths[1].exists());
    assert!(paths[2].exists());
    assert!(
        root.join("executions")
            .join(competing_task)
            .join(format!("{}.json", competing.execution_id))
            .exists()
    );
    drop(held);
    let _ = fs::remove_dir_all(root);
}

/// Production-boundary regression: a live guard for one task cannot authorize saving
/// another task's record. Its private construction prevents arbitrary file descriptors from
/// entering this API. Uses local temporary state only, with low setup cost.
#[test]
fn held_task_lock_cannot_authorize_another_tasks_record() {
    let root = std::env::temp_dir().join(format!(
        "koolade-execution-retention-forged-lock-{}",
        uuid::Uuid::new_v4()
    ));
    let _home = crate::test_support::KooladeHomeGuard::set(&root);
    let owner = owner_instance_id().unwrap();
    let task_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let held = super::super::super::super::try_task_guard(&task_id)
        .unwrap()
        .unwrap();
    let mut completed = record();
    completed.task_id = uuid::Uuid::new_v4().hyphenated().to_string();
    completed.owner_instance_id = owner.clone();
    let result =
        super::super::super::super::store::save_with_held_task_lock(&completed, Some(&held));
    assert!(result.is_err());
    assert!(
        load(&completed.task_id, &completed.execution_id)
            .unwrap()
            .is_none()
    );
    let _ = fs::remove_dir_all(root);
}
