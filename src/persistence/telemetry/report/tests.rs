use super::*;

#[test]
fn task_and_feature_costs_preserve_unpriced_records_and_genuine_zero() {
    let mut free = row("one", "feature", "implementation", 0, 2);
    free.estimated_cost_usd_micros = Some(0);
    let mut unpriced = free.clone();
    unpriced.estimated_cost_usd_micros = None;
    unpriced.estimated_cost_usd_cents = None;
    let mut legacy = unpriced.clone();
    legacy.task = Some("two".into());
    legacy.estimated_cost_usd_cents = Some(2);
    let active = row("one", "feature", "active_implementation", 0, 2);
    let records = [free, unpriced, legacy, active];
    let task = for_task(&records, "one");
    assert_eq!(task.estimated_cost_usd_micros, Some(0));
    assert_eq!(task.unpriced_records, 1);
    assert_eq!(task.by_harness_model[0].unpriced_records, 1);
    let feature = for_feature(&records, "feature");
    assert_eq!(feature.estimated_cost_usd_micros, Some(20_000));
    assert_eq!(feature.unpriced_records, 1);
    assert_eq!(
        feature
            .by_phase
            .iter()
            .map(|p| p.unpriced_records)
            .sum::<usize>(),
        1
    );
}

fn row(task: &str, feature: &str, phase: &str, started: i64, duration: u64) -> InvocationRecord {
    let mut record = InvocationRecord::new("project", "pi");
    record.task = Some(task.into());
    record.feature = Some(feature.into());
    record.phase = Some(phase.into());
    record.started_at = DateTime::from_timestamp_millis(started);
    record.ended_at = DateTime::from_timestamp_millis(started + duration as i64);
    record.duration_millis = Some(duration);
    record.model_calls = Some(1);
    record.input_tokens = Some(10);
    record.output_tokens = Some(5);
    record.total_tokens = Some(15);
    record.estimated_cost_usd_micros = Some(125);
    record
}

#[test]
fn task_and_feature_rollups_reconcile_and_keep_active_time_separate() {
    let mut active = row("t1", "F1", "active_implementation", 100, 80);
    active.model_calls = Some(0);
    let records = vec![
        row("t1", "F1", "implementation", 100, 40),
        active,
        row("t2", "F1", "repair", 200, 60),
        row("t3", "F2", "implementation", 100, 999),
    ];
    let task = for_task(&records, "t1");
    let feature = for_feature(&records, "F1");
    assert_eq!(task.active_implementation_millis, 80);
    assert_eq!(task.model_calls, Some(1));
    assert_eq!(task.input_tokens, Some(10));
    assert_eq!(feature.model_calls, Some(2));
    assert_eq!(feature.input_tokens, Some(20));
    assert_eq!(feature.estimated_cost_usd_micros, Some(250));
}

#[test]
fn missing_usage_stays_unknown_instead_of_zero() {
    let mut record = row("t1", "F1", "implementation", 100, 40);
    record.input_tokens = None;
    record.output_tokens = None;
    record.total_tokens = None;
    record.estimated_cost_usd_micros = None;
    record.estimated_cost_usd_cents = None;
    let report = for_task(&[record], "t1");
    assert_eq!(report.input_tokens, None);
    assert_eq!(report.total_tokens, None);
    assert_eq!(report.estimated_cost_usd_micros, None);
}

#[test]
fn provider_api_and_model_request_identity_are_kept_separate() {
    let mut first = row("t1", "F1", "implementation", 100, 40);
    first.provider = Some("provider-a".into());
    first.api = Some("messages".into());
    first.model = Some("same-model".into());
    first.requested_model = Some("alias-a".into());
    first.thinking_level = Some("high".into());
    let mut second = first.clone();
    second.provider = Some("provider-b".into());
    second.api = Some("responses".into());
    second.requested_model = Some("alias-b".into());
    let report = for_task(&[first, second], "t1");
    assert_eq!(report.by_harness_model.len(), 2);
    assert!(report.by_harness_model.iter().any(|item| {
        item.provider.as_deref() == Some("provider-a")
            && item.api.as_deref() == Some("messages")
            && item.model.as_deref() == Some("same-model")
            && item.requested_model.as_deref() == Some("alias-a")
            && item.thinking_level.as_deref() == Some("high")
    }));
}
