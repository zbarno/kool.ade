use super::*;

/// Production boundary: the private Manager activity store must retain an
/// unresolved run checkpoint across its rolling history limit. Invariant:
/// restart can replay the exact event batch until an outcome is appended.
/// External dependencies: none. Setup cost: one temporary local state root.
#[test]
fn rolling_retention_keeps_a_pending_manager_checkpoint_until_outcome() {
    let mut environment = crate::test_support::ProcessEnvironmentGuard::new();
    let home = std::env::temp_dir().join(format!(
        "manager-checkpoint-home-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    environment.set("KOOLADE_HOME", &home);
    let slug = format!("manager-checkpoint-{}", uuid::Uuid::new_v4());
    let checkpoint = crate::domain::ManagerEventCheckpointV1::from_messages(
        &["saved event".into()],
        None,
        None,
        None,
    )
    .unwrap();
    let run_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let mut start = ChatMessage::new(crate::domain::ChatRole::System, "Manager started", None);
    start.manager_run_event = Some(crate::domain::ManagerRunEventV1 {
        run_id: run_id.clone(),
        sequence: 1,
        outcome: crate::domain::ManagerRunOutcomeV1::Started,
        checkpoint: Some(checkpoint.clone()),
        checkpoint_cursor: checkpoint.cursor,
        checkpoint_sha256: checkpoint.sha256.clone(),
        retry_after_unix_ms: None,
    });
    append(&slug, std::slice::from_ref(&start)).unwrap();
    let chatter = (0..320)
        .map(|index| {
            ChatMessage::new(
                crate::domain::ChatRole::System,
                format!("synthetic event {index}"),
                None,
            )
        })
        .collect::<Vec<_>>();
    append(&slug, &chatter).unwrap();
    let loaded = load(&slug);
    assert!(loaded.iter().any(|message| message.id == start.id));
    assert!(loaded.iter().any(|message| {
        message
            .manager_run_event
            .as_ref()
            .is_some_and(|event| event.checkpoint.as_ref() == Some(&checkpoint))
    }));
    assert_eq!(
        load(&slug)
            .iter()
            .filter_map(|message| message.manager_run_event.as_ref())
            .find(|event| event.run_id == run_id)
            .unwrap()
            .sequence,
        1,
        "durable sequencing must not depend on the retained UI window"
    );

    let mut completed =
        ChatMessage::new(crate::domain::ChatRole::System, "Manager completed", None);
    completed.manager_run_event = Some(crate::domain::ManagerRunEventV1 {
        run_id: run_id.clone(),
        sequence: 2,
        outcome: crate::domain::ManagerRunOutcomeV1::Completed,
        checkpoint: None,
        checkpoint_cursor: checkpoint.cursor,
        checkpoint_sha256: checkpoint.sha256,
        retry_after_unix_ms: None,
    });
    append(&slug, &[completed]).unwrap();
    assert!(
        load(&slug).iter().any(|message| message.id == start.id),
        "a retained terminal event keeps its run anchor for restart sequence validation"
    );
    let events = load(&slug)
        .into_iter()
        .filter_map(|message| message.manager_run_event)
        .collect::<Vec<_>>();
    let mut previous = None;
    for event in events {
        if event.run_id == run_id {
            event.validate_after(previous.as_ref()).unwrap();
            previous = Some(event);
        }
    }
}

#[test]
fn retention_drops_old_terminal_run_chains_atomically() {
    let checkpoint = crate::domain::ManagerEventCheckpointV1::from_messages(
        &["old terminal run".into()],
        None,
        None,
        None,
    )
    .unwrap();
    let run_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let mut started = ChatMessage::new(crate::domain::ChatRole::System, "Started", None);
    started.manager_run_event = Some(crate::domain::ManagerRunEventV1 {
        run_id: run_id.clone(),
        sequence: 1,
        outcome: crate::domain::ManagerRunOutcomeV1::Started,
        checkpoint: Some(checkpoint.clone()),
        checkpoint_cursor: checkpoint.cursor,
        checkpoint_sha256: checkpoint.sha256.clone(),
        retry_after_unix_ms: None,
    });
    let mut completed = ChatMessage::new(crate::domain::ChatRole::System, "Completed", None);
    completed.manager_run_event = Some(crate::domain::ManagerRunEventV1 {
        run_id: run_id.clone(),
        sequence: 2,
        outcome: crate::domain::ManagerRunOutcomeV1::Completed,
        checkpoint: None,
        checkpoint_cursor: checkpoint.cursor,
        checkpoint_sha256: checkpoint.sha256,
        retry_after_unix_ms: None,
    });
    let mut history = vec![started.clone(), completed.clone()];
    history.extend(
        (0..KEEP_MESSAGES).map(|i| {
            ChatMessage::new(crate::domain::ChatRole::System, format!("recent {i}"), None)
        }),
    );
    let retained = retain_recent_and_pending(history);
    assert!(!retained.iter().any(|message| message.id == started.id));
    assert!(!retained.iter().any(|message| message.id == completed.id));
}

#[test]
fn retention_keeps_old_terminal_chain_with_a_sequence_gap() {
    let checkpoint = crate::domain::ManagerEventCheckpointV1::from_messages(
        &["broken terminal run".into()],
        None,
        None,
        None,
    )
    .unwrap();
    let run_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let mut started = ChatMessage::new(crate::domain::ChatRole::System, "Started", None);
    started.manager_run_event = Some(crate::domain::ManagerRunEventV1 {
        run_id: run_id.clone(),
        sequence: 1,
        outcome: crate::domain::ManagerRunOutcomeV1::Started,
        checkpoint: Some(checkpoint.clone()),
        checkpoint_cursor: checkpoint.cursor,
        checkpoint_sha256: checkpoint.sha256.clone(),
        retry_after_unix_ms: None,
    });
    let mut completed = ChatMessage::new(crate::domain::ChatRole::System, "Completed", None);
    completed.manager_run_event = Some(crate::domain::ManagerRunEventV1 {
        run_id,
        sequence: 3,
        outcome: crate::domain::ManagerRunOutcomeV1::Completed,
        checkpoint: None,
        checkpoint_cursor: checkpoint.cursor,
        checkpoint_sha256: checkpoint.sha256,
        retry_after_unix_ms: None,
    });
    let mut history = vec![started.clone(), completed.clone()];
    history.extend(
        (0..KEEP_MESSAGES).map(|i| {
            ChatMessage::new(crate::domain::ChatRole::System, format!("recent {i}"), None)
        }),
    );
    let retained = retain_recent_and_pending(history);
    assert!(retained.iter().any(|message| message.id == started.id));
    assert!(retained.iter().any(|message| message.id == completed.id));
}
