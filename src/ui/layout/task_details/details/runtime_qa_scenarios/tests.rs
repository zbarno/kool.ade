use super::{paint_proposal, paint_running_status};
use crate::ui::task_detail;

#[test]
fn running_proposal_shows_progress_without_action_controls() {
    let mut output = egui::Context::default().run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640.0, 480.0),
            )),
            ..Default::default()
        },
        paint_running_status,
    );
    let text = rendered_text(&output);
    assert!(text.contains("Runtime QA is in progress for this approved proposal"));
    assert!(text.contains("Scenario actions are unavailable until this run finishes."));
    assert!(!text.contains("Task Details actions are unavailable"));
    assert!(!text.contains("Approve these exact scenarios"));
    assert!(!text.contains("fresh Runtime QA request"));
    output.textures_delta.clear();
}

#[test]
fn incomplete_report_revision_keeps_independent_correction_control_visible() {
    let proposal = task_detail::RuntimeQaScenarioProposal {
        prepare_empty_desktop_fixture: false,
        qa_run_id: "00000000-0000-4000-8000-000000000001".into(),
        headless_workflow: false,
        visual_decision_recorded: false,
        visual_review: None,
        task_revision: 12,
        proposal_sha256: Some("a".repeat(64)),
        scenarios: vec![crate::runtime_qa::QaScenarioV1 {
            schema_version: 1,
            id: "00000000-0000-4000-8000-000000000002".into(),
            requirement_ids: vec!["REQ-1".into()],
            preconditions: Vec::new(),
            steps: vec![crate::runtime_qa::QaScenarioStepV1 {
                driver_action: crate::runtime_qa::QaDriverActionV1::WaitForWindow,
                expected_state: None,
                screenshot_checkpoint: false,
            }],
            expected_results: vec!["The criterion is observed".into()],
            negative_paths: Vec::new(),
            visual_expectations: Vec::new(),
            redaction_regions: Vec::new(),
            priority: 1,
        }],
        supplemental_evidence: Vec::new(),
        operator_observations: None,
        approved: false,
        approved_execution_target: None,
        computer_qa_available: false,
        infrastructure_retry: false,
        incomplete_report_revision: true,
        qa_correction_available: true,
        synthesis_status: None,
        running: false,
        stale: true,
    };
    let mut surface = crate::ui::card_test_support::CardProbe::default();
    let mut output = egui::Context::default().run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 1000.0),
            )),
            ..Default::default()
        },
        |ui| paint_proposal(ui, &mut surface, "task.md", &proposal, true),
    );
    let text = rendered_text(&output);
    assert!(text.contains("Correct the blocked implementation"));
    assert!(text.contains("Approve correction and resume implementation"));
    output.textures_delta.clear();
}

fn rendered_text(output: &egui::FullOutput) -> String {
    output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}
