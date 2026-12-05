use super::*;

pub(super) const NATIVE_PLAN: &str = "## Intent\nImprove the project outline.\n\n## Current Behavior\nThe outline is hard to scan.\n\n## Desired Behavior\nReaders can find each project phase.\n\n## Scope\n- Update outline headings.\n\n## Affected Product Areas\nProject outline in `product:overview`\n\n## Requirements\n- Identify each project phase.\n\n## Decisions and Assumptions\nAdd phase headings and verify navigation with the existing outline test.\n\n## Acceptance Criteria\n- The outline lists the project phases in order.";

pub(super) struct Drafter {
    pub(super) calls: Arc<AtomicUsize>,
    pub(super) release: Option<Arc<AtomicBool>>,
    pub(super) plan: String,
}
impl AiHarness for Drafter {
    fn label(&self) -> String {
        "fixture planning author".into()
    }
    fn check_available(&self) -> Result<String, crate::error::AppError> {
        Ok(self.label())
    }
    fn execute(&self, request: &PlanningRequest) -> Result<HarnessOutcome, crate::error::AppError> {
        assert_eq!(
            request.prompt_manifest.as_ref().unwrap().role_version,
            "workflow_draft/v1"
        );
        let markdown = match self.calls.fetch_add(1, Ordering::SeqCst) {
            0 => {
                if let Some(release) = &self.release {
                    let limit = Instant::now() + Duration::from_secs(25);
                    while !release.load(Ordering::Acquire) {
                        assert!(Instant::now() < limit, "pause was never issued");
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                assert!(request.prompt_body.contains("specification.generate"));
                assert!(request.prompt_body.contains("source_sha"));
                "Feature specification for a clearer project outline."
            }
            1 => {
                assert!(request.prompt_body.contains("planning.generate"));
                assert!(
                    request
                        .prompt_body
                        .contains("Feature specification for a clearer project outline.")
                );
                &self.plan
            }
            _ => panic!("unexpected generation"),
        };
        Ok(HarnessOutcome {
            final_text: serde_json::json!({"schema_version":1,"markdown":markdown}).to_string(),
            envelope: None,
            stderr_tail: String::new(),
        })
    }
}

pub(super) fn configure_author_price() -> String {
    use crate::persistence::telemetry::pricing::{self, Billing, InputRates, ModelPrice, Schedule};
    let prior = pricing::load().unwrap();
    let schedule = Schedule {
        version: 1,
        models: vec![ModelPrice {
            harness: "fixture".into(),
            provider: "fixture-provider".into(),
            model: "fixture-model".into(),
            billing: Billing::Metered {
                input: InputRates::Combined { rate: 1_000_000 },
                output: 2_000_000,
            },
        }],
    };
    pricing::replace(&prior.revision(), &schedule).unwrap();
    schedule.revision()
}

pub(super) fn verify_planning_usage(
    store: &crate::artifacts::planning_store::PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    price_revision: &str,
) {
    use crate::core::executable_workflow::usage::{self, ProviderOperation, UsageEvidence};
    let records = usage::load(store, key, execution).unwrap();
    assert_eq!(records.len(), 3);
    let author = &records[0];
    assert!(matches!(
        author.attempt.operation,
        ProviderOperation::Generate { attempt: 1 }
    ));
    let UsageEvidence::Recorded(saved) = &author.evidence else {
        panic!("missing timed author attempt");
    };
    assert_eq!(saved.calls.len(), 1);
    let applied = &saved.prices["workflow-author-fixture"];
    assert_eq!(applied.revision, price_revision);
    assert_eq!(applied.usd_micros, Some(18));
    assert_eq!(saved.calls[0].total_tokens, Some(13));
    assert_eq!(saved.calls[0].reasoning_tokens, Some(2));
    assert_eq!(saved.calls[0].estimated_cost_usd_micros, None);
    assert!(records[1..].iter().all(|r| matches!(
        r.attempt.operation,
        ProviderOperation::Draft { .. }
    ) && matches!(&r.evidence, UsageEvidence::Recorded(v) if v.calls.is_empty())));
}
