use super::*;

fn view() -> FailedChecklistView {
    FailedChecklistView {
        prior_decision_uid: "decision".into(),
        review_sha256: "a".repeat(64),
        items: Vec::new(),
    }
}

#[test]
fn invalidation_evicts_only_the_task_preview_and_pending_load() {
    let mut state = Cache {
        successful: HashMap::from([
            ("root\0ticket\0task-a\0rev".into(), (Instant::now(), view())),
            ("root\0ticket\0task-b\0rev".into(), (Instant::now(), view())),
        ]),
        loading: HashMap::from([
            ("root\0ticket\0task-a\0rev".into(), 4),
            ("root\0ticket\0task-b\0rev".into(), 5),
        ]),
        retry_after: HashMap::from([
            ("root\0ticket\0task-a\0rev".into(), Instant::now()),
            ("root\0ticket\0task-b\0rev".into(), Instant::now()),
        ]),
    };

    evict_task_entries(&mut state, "root\0ticket\0task-a\0");

    assert!(
        state
            .successful
            .keys()
            .all(|key| key.starts_with("root\0ticket\0task-b\0"))
    );
    assert_eq!(
        state.loading,
        HashMap::from([("root\0ticket\0task-b\0rev".into(), 5)])
    );
    assert!(
        state
            .retry_after
            .keys()
            .all(|key| key.starts_with("root\0ticket\0task-b\0"))
    );
}

#[test]
fn unrelated_load_completion_is_kept_after_task_eviction() {
    let key_a = "root\0ticket\0task-a\0rev";
    let key_b = "root\0ticket\0task-b\0rev";
    let mut state = Cache {
        successful: HashMap::new(),
        loading: HashMap::from([(key_a.into(), 4), (key_b.into(), 5)]),
        retry_after: HashMap::new(),
    };

    evict_task_entries(&mut state, "root\0ticket\0task-a\0");
    complete_load(&mut state, key_b, 5, Some(view()));

    assert!(state.loading.is_empty());
    assert!(state.successful.contains_key(key_b));
}

#[test]
fn stale_completion_cannot_replace_a_new_load_for_the_same_task() {
    let key = "root\0ticket\0task-a\0rev";
    let mut state = Cache {
        successful: HashMap::new(),
        loading: HashMap::from([(key.into(), 9)]),
        retry_after: HashMap::new(),
    };

    complete_load(&mut state, key, 4, Some(view()));

    assert_eq!(state.loading.get(key), Some(&9));
    assert!(state.successful.is_empty());

    complete_load(&mut state, key, 9, Some(view()));
    assert!(state.loading.is_empty());
    assert!(state.successful.contains_key(key));
}

#[test]
fn failed_read_is_cached_for_a_bounded_negative_ttl() {
    let key = "root\0ticket\0task-a\0rev";
    let mut state = Cache {
        successful: HashMap::new(),
        loading: HashMap::from([(key.into(), 9)]),
        retry_after: HashMap::new(),
    };
    let before = Instant::now();

    complete_load(&mut state, key, 9, None);
    let after = Instant::now();

    let retry_at = state.retry_after.get(key).expect("failed read is cached");
    assert!((before + CACHE_TTL..=after + CACHE_TTL).contains(retry_at));
    assert!(state.successful.is_empty());
}
