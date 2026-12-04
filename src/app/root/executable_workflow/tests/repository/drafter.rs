use super::*;

pub(super) const NATIVE_PLAN: &str = "## Intent\nImprove the project outline.\n\n## Current Behavior\nThe outline is hard to scan.\n\n## Desired Behavior\nReaders can find each project phase.\n\n## Scope\n- Update outline headings.\n\n## Affected Product Areas\nProject outline in `product:overview`\n\n## Requirements\n- Identify each project phase.\n\n## Decisions and Assumptions\nAdd phase headings and verify navigation with the existing outline test.\n\n## Acceptance Criteria\n- The outline lists the project phases in order.";

pub(super) struct Drafter(pub(super) Arc<AtomicUsize>, pub(super) String);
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
        let markdown = match self.0.fetch_add(1, Ordering::SeqCst) {
            0 => {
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
                &self.1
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
