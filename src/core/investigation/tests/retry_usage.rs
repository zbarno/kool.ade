use super::*;
use std::sync::atomic::AtomicUsize;

struct RetryHarness {
    response: String,
    attempt: AtomicUsize,
}

impl AiHarness for RetryHarness {
    fn label(&self) -> String {
        "investigation fixture".into()
    }
    fn check_available(&self) -> Result<String, crate::error::AppError> {
        Ok(self.label())
    }
    fn execute(&self, request: &PlanningRequest) -> Result<HarnessOutcome, crate::error::AppError> {
        let first = self.attempt.fetch_add(1, Ordering::SeqCst) == 0;
        request
            .progress_tx
            .send(LiveProgress {
                model_calls: vec![crate::harness::ModelCallUsage {
                    call_id: "provider-turn-0".into(),
                    total_tokens: Some(if first { 13 } else { 17 }),
                    ..Default::default()
                }],
                ..Default::default()
            })
            .unwrap();
        StaticHarness(if first {
            "{}".into()
        } else {
            self.response.clone()
        })
        .execute(request)
    }
}

#[test]
fn uncertain_agent_item_becomes_review_with_evidence() {
    let (root, local_root, state, _) = fixture();
    let response = serde_json::json!({"schema_version":2,"assistant_message":"Repository evidence cannot establish retention policy.",
        "document_updates":[],"open_items_updated":[{"id":"CLR-001","authority":"Review",
            "recommendation":"Provisionally retain only the last ten queries.",
            "evidence":"src/search.rs has no persistence or retention contract."}],"next_question_id":null}).to_string();
    let harness = RetryHarness {
        response,
        attempt: 0.into(),
    };
    let (progress, _events) = mpsc::channel();
    let (updated, _) = run(
        &state,
        "CLR-001",
        &harness,
        progress,
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    assert_eq!(updated.items[0].authority, Authority::Review);
    assert!(!updated.items[0].recommendation.is_empty());
    assert!(!updated.items[0].evidence.is_empty());
    let item_uid = updated.items[0].uid.as_deref().unwrap();
    let slug = crate::persistence::project_slug(&root.canonicalize().unwrap());
    let (records, skipped) = crate::persistence::telemetry::load(&slug);
    assert_eq!(skipped, 0);
    let rows: Vec<_> = records
        .iter()
        .filter(|record| record.phase.as_deref() == Some("planning_investigation"))
        .collect();
    let [first, second] = rows.as_slice() else {
        panic!("expected both provider attempts")
    };
    assert!(first.execution_id.is_some() && first.execution_id != second.execution_id);
    for (record, tokens) in [(first, 13), (second, 17)] {
        assert_eq!(record.task.as_deref(), Some(item_uid));
        assert_eq!(record.execution_target.as_deref(), Some(item_uid));
        assert_eq!(record.feature.as_deref(), Some("CHG-001"));
        assert_eq!(record.total_tokens, Some(tokens));
        assert_eq!(record.estimated_cost_usd_micros, None);
    }
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(local_root);
}
