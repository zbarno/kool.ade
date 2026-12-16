use super::*;

#[test]
fn execution_records_validate_and_round_trip_outside_the_repository() {
    let root =
        std::env::temp_dir().join(format!("koolade-execution-record-{}", uuid::Uuid::new_v4()));
    let _home = crate::test_support::KooladeHomeGuard::set(&root);
    let mut record = record();
    let owner = owner_instance_id().unwrap();
    assert_eq!(owner, owner_instance_id().unwrap());
    record.owner_instance_id = owner.clone();
    let task_lock: fs::File = try_task_lock(&record.task_id).unwrap().unwrap();
    assert!(try_task_lock(&record.task_id).unwrap().is_none());
    drop(task_lock);
    assert!(try_task_lock(&record.task_id).unwrap().is_some());
    save(&record).unwrap();
    assert_eq!(unfinished_for_owner(&owner).unwrap(), vec![record.clone()]);
    assert_eq!(
        load(&record.task_id, &record.execution_id).unwrap(),
        Some(record.clone())
    );
    assert!(root.join("executions").join(&record.task_id).exists());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn latest_task_execution_record_uses_persisted_update_order() {
    let root =
        std::env::temp_dir().join(format!("koolade-execution-latest-{}", uuid::Uuid::new_v4()));
    let _home = crate::test_support::KooladeHomeGuard::set(&root);
    let mut earlier = record();
    earlier.updated_at_unix_ms = 20;
    earlier.started_at_unix_ms = 10;
    let mut later = record();
    later.task_id = earlier.task_id.clone();
    later.updated_at_unix_ms = 30;
    later.started_at_unix_ms = 25;
    save(&earlier).unwrap();
    save(&later).unwrap();

    assert_eq!(latest_for_task(&earlier.task_id).unwrap(), Some(later));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn display_latest_indexes_500_records_and_tracks_file_mutations() {
    let root = std::env::temp_dir().join(format!("koolade-display-index-{}", uuid::Uuid::new_v4()));
    let task_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let mut records = Vec::new();
    for order in 1..=500 {
        let mut item = record();
        item.task_id = task_id.clone();
        item.updated_at_unix_ms = order;
        item.started_at_unix_ms = order;
        save_at(&root, &item).unwrap();
        records.push(item);
    }
    assert_eq!(
        store::latest_for_task_display_at_for_test(&root, &task_id).unwrap(),
        Some(records[499].clone())
    );
    store::LOAD_COUNTS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .insert(task_id.clone(), 0);
    assert_eq!(
        store::latest_for_task_display_at_for_test(&root, &task_id).unwrap(),
        Some(records[499].clone())
    );
    #[cfg(unix)]
    assert_eq!(
        store::LOAD_COUNTS.get().unwrap().lock().unwrap()[&task_id],
        1,
        "warm lookup should read only the selected record"
    );
    #[cfg(not(unix))]
    assert_eq!(
        store::LOAD_COUNTS.get().unwrap().lock().unwrap()[&task_id],
        500,
        "platforms without stable file identity should use the durable scan"
    );

    let mut replacement = records[120].clone();
    replacement.updated_at_unix_ms = 600;
    replacement.started_at_unix_ms = 600;
    let replacement_path = root
        .join("executions")
        .join(&task_id)
        .join(format!("{}.json", replacement.execution_id));
    let old_len = fs::metadata(&replacement_path).unwrap().len();
    let replacement_len = serde_json::to_vec(&replacement).unwrap().len() as u64;
    assert_eq!(replacement_len, old_len);
    #[cfg(unix)]
    let old_inode = {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(&replacement_path).unwrap().ino()
    };
    save_at(&root, &replacement).unwrap();
    assert_eq!(fs::metadata(&replacement_path).unwrap().len(), old_len);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_ne!(fs::metadata(&replacement_path).unwrap().ino(), old_inode);
    }
    assert_eq!(
        store::latest_for_task_display_at_for_test(&root, &task_id).unwrap(),
        Some(replacement.clone())
    );

    fs::remove_file(
        root.join("executions")
            .join(&task_id)
            .join(format!("{}.json", replacement.execution_id)),
    )
    .unwrap();
    assert_eq!(
        store::latest_for_task_display_at_for_test(&root, &task_id).unwrap(),
        Some(records[499].clone())
    );

    let corrupt = records[498].execution_id.clone();
    let corrupt_path = root
        .join("executions")
        .join(&task_id)
        .join(format!("{corrupt}.json"));
    assert_ne!(corrupt, records[499].execution_id);
    fs::write(&corrupt_path, b"invalid").unwrap();
    assert!(store::latest_for_task_display_at_for_test(&root, &task_id).is_err());
    let _ = fs::remove_dir_all(root);
}

#[path = "record_store/retention.rs"]
mod retention;
