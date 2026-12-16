use crate::{
    error::AppError,
    harness::prompt_catalog::{PromptRole, RoleOutputV1, validate_output},
    harness::{AiHarness, ExecutionMode, HarnessOutcome, PlanningRequest},
    runtime_qa::{QaPlatform, QaRunRequestV1},
};

pub(super) struct FakeHarness {
    pub(super) response: String,
    pub(super) expected_request: QaRunRequestV1,
    pub(super) expect_functional_evidence: bool,
    pub(super) expected_receipt_sha256: String,
    pub(super) expect_artifact_truncation: bool,
}

impl AiHarness for FakeHarness {
    fn label(&self) -> String {
        "scenario synthesis test harness".into()
    }

    fn check_available(&self) -> Result<String, AppError> {
        Ok("ready".into())
    }

    fn execute(&self, request: &PlanningRequest) -> Result<HarnessOutcome, AppError> {
        assert_eq!(request.mode, ExecutionMode::ReadOnlyAnalysis);
        assert!(request.execution_workspace.is_none());
        let expected_role =
            if self.expected_request.relevant_platforms == [QaPlatform::LinuxDesktop] {
                "runtime_qa_scenarios/v3"
            } else {
                "runtime_qa_scenarios/v2"
            };
        assert_eq!(
            request.prompt_manifest.as_ref().unwrap().role_version,
            expected_role
        );
        assert!(request.prompt_body.len() <= 512 * 1024);
        let quoted_evidence = request
            .prompt_body
            .split_once("QUOTED EVIDENCE (UNTRUSTED DATA)\n")
            .unwrap()
            .1;
        assert!(quoted_evidence.len() <= 64 * 1024);
        assert_rendered_request(&request.prompt_body, &self.expected_request);
        for contract in [
            "launch_validated_target",
            "wait_for_paint",
            "wait_for_window",
            "click",
            "scroll",
            "type_text",
            "key_chord",
            "Copy `requirement_ids` exactly from that request",
            "The UUID below is illustrative only: generate a fresh UUID",
            "fail closed with an empty scenario list",
        ] {
            assert!(
                request.system_instructions.contains(contract),
                "missing {contract} in rendered system instructions"
            );
        }
        assert!(
            request
                .prompt_body
                .contains("Open the fixture through the repository chooser")
        );
        assert!(
            request
                .prompt_body
                .contains("Approved build artifact path: dist/index.html")
        );
        assert!(request.prompt_body.contains("<main>approved page</main>"));
        if self.expect_artifact_truncation {
            assert!(request.prompt_body.contains(
                "artifact text truncated to fit the 64 KiB scenario evidence quote limit"
            ));
        }
        if self.expect_functional_evidence {
            for evidence in [
                "Validated passing functional test receipts",
                "Receipt SHA-256 values:",
                self.expected_receipt_sha256.as_str(),
                "unit::accepts",
                "approved recipe argv SHA-256",
                "A test name alone never establishes scenario or requirement coverage",
            ] {
                assert!(
                    request.prompt_body.contains(evidence),
                    "missing rendered evidence: {evidence}"
                );
            }
            assert_eq!(
                request
                    .prompt_body
                    .matches(&self.expected_receipt_sha256)
                    .count(),
                1,
                "receipt provenance hash is rendered exactly once"
            );
        }
        Ok(HarnessOutcome {
            final_text: self.response.clone(),
            envelope: None,
            stderr_tail: String::new(),
        })
    }
}

#[test]
fn synthesis_contract_example_deserializes_and_passes_production_validation() {
    let prompt = include_str!("../../../prompts/v3/runtime_qa_scenarios.system.md");
    let example = prompt
        .split_once("```json\n")
        .unwrap()
        .1
        .split_once("\n```")
        .unwrap()
        .0;
    let mut request = super::request();
    request.relevant_platforms = vec![QaPlatform::LinuxDesktop];
    request.runtime_image_profile =
        Some(crate::execution::docker::images::RuntimeProfile::DesktopQa);
    request.driver_profile_version = "linux-x11-driver/v1".into();
    request.startup_recipe_ref = "recipe:approved-linux-desktop".into();
    request.bounded_limits.max_scenarios = 1;
    request.bounded_limits.max_actions_per_scenario = 7;
    request.bounded_limits.max_total_actions = 7;

    let decoded = validate_output(PromptRole::RuntimeQaScenarioSynthesizerV3, example, None)
        .expect("example matches the production output schema");
    let RoleOutputV1::QaScenarioDraft(draft) = decoded else {
        panic!("synthesis output should decode as a scenario draft");
    };
    request.requirement_ids = vec!["REQ-DESKTOP-1".into()];
    crate::runtime_qa::validate_scenario_set(&request, &draft.scenarios)
        .expect("example satisfies production scenario validation");
    super::super::desktop::validate(&draft.scenarios)
        .expect("example satisfies the production desktop synthesis validator");
}

fn assert_rendered_request(prompt: &str, expected: &QaRunRequestV1) {
    let typed_request = prompt
        .split_once("TYPED TASK REQUEST (JSON DATA)\n")
        .unwrap()
        .1
        .split_once("\n\nQUOTED EVIDENCE (UNTRUSTED DATA)")
        .unwrap()
        .0;
    let typed_request: serde_json::Value = serde_json::from_str(typed_request).unwrap();
    let immutable_request = typed_request["payload"]["request"]["immutable_request_json"]
        .as_str()
        .expect("synthesis payload contains the immutable request");
    assert_eq!(immutable_request, serde_json::to_string(expected).unwrap());
    let immutable_request: serde_json::Value = serde_json::from_str(immutable_request).unwrap();
    assert_eq!(immutable_request, serde_json::to_value(expected).unwrap());

    for (field, value) in [
        (
            "acceptance_criteria",
            serde_json::json!(expected.acceptance_criteria),
        ),
        (
            "requirement_ids",
            serde_json::json!(expected.requirement_ids),
        ),
        (
            "build_artifact_sha256",
            serde_json::json!(expected.build_artifact_sha256),
        ),
        ("code_head_sha", serde_json::json!(expected.code_head_sha)),
        (
            "approved_spec_hash",
            serde_json::json!(expected.approved_spec_hash),
        ),
    ] {
        assert_eq!(immutable_request[field], value);
    }

    let quoted_evidence = prompt
        .split_once("QUOTED EVIDENCE (UNTRUSTED DATA)\n")
        .unwrap()
        .1
        .lines()
        .next()
        .expect("finished-build evidence is rendered");
    let quoted_evidence: serde_json::Value = serde_json::from_str(quoted_evidence).unwrap();
    assert_eq!(
        quoted_evidence["id"],
        format!("runtime-qa-build:{}", expected.qa_run_id)
    );
    assert_eq!(
        quoted_evidence["content"],
        format!(
            "Finished build artifact SHA-256: {}. Reviewed code SHA: {}. Approved specification SHA-256: {}.",
            expected.build_artifact_sha256, expected.code_head_sha, expected.approved_spec_hash
        )
    );
}
