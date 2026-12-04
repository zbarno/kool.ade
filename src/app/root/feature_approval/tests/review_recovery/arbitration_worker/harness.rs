use std::sync::{Arc, Mutex};

struct ArbitrationHarness {
    replies: Arc<Mutex<std::collections::VecDeque<String>>>,
    prompts: Arc<Mutex<Vec<String>>>,
}

impl crate::harness::AiHarness for ArbitrationHarness {
    fn label(&self) -> String {
        "arbitration integration fixture".into()
    }

    fn check_available(&self) -> Result<String, crate::error::AppError> {
        Ok(self.label())
    }

    fn execute(
        &self,
        request: &crate::harness::PlanningRequest,
    ) -> Result<crate::harness::HarnessOutcome, crate::error::AppError> {
        self.prompts
            .lock()
            .unwrap()
            .push(request.prompt_body.clone());
        if request.review_identity.is_some() {
            request
                .progress_tx
                .send(crate::harness::LiveProgress {
                    model_calls: vec![crate::harness::ModelCallUsage {
                        call_id: "arbitration-call".into(),
                        total_tokens: Some(37),
                        ..Default::default()
                    }],
                    ..Default::default()
                })
                .expect("review telemetry observer");
        }
        let response = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("the Manager and arbitration each receive a fixture response");
        Ok(crate::harness::HarnessOutcome {
            final_text: response,
            envelope: None,
            stderr_tail: String::new(),
        })
    }
}

pub(super) fn harness(
    replies: Arc<Mutex<std::collections::VecDeque<String>>>,
    prompts: Arc<Mutex<Vec<String>>>,
) -> Box<dyn crate::harness::AiHarness> {
    Box::new(ArbitrationHarness { replies, prompts })
}

pub(super) fn assert_review_usage(
    root: &std::path::Path,
    outcome: &crate::app::root::plan_review::PlanReviewOutcome,
) {
    let slug = crate::persistence::project_slug(&root.canonicalize().unwrap());
    let (records, _) = crate::persistence::telemetry::load(&slug);
    let rows: Vec<_> = records
        .iter()
        .filter(|r| r.execution_id.as_deref() == Some(outcome.reviewer_run_id.as_str()))
        .collect();
    let [record] = rows.as_slice() else {
        panic!("expected one reviewer call")
    };
    assert_eq!(record.phase.as_deref(), Some("independent_plan_review"));
    assert_eq!(record.feature.as_deref(), Some(outcome.feature_id.as_str()));
    assert_eq!(
        record.session.as_deref(),
        Some(outcome.reviewer_session_id.as_str())
    );
    assert_eq!(record.total_tokens, Some(37));
    assert_eq!(record.estimated_cost_usd_micros, None);
}
