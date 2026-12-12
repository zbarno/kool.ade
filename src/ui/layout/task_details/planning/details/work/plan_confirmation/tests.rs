use crate::core::planning_work::{PlanConfirmationV1, PlanNotReadyCause, WorkStatus};

fn rendered_lead(status: WorkStatus, payload: &PlanConfirmationV1) -> Vec<String> {
    rendered_lead_with_flags(status, payload, false, false)
}

fn rendered_lead_with_flags(
    status: WorkStatus,
    payload: &PlanConfirmationV1,
    review_failed: bool,
    confirmed: bool,
) -> Vec<String> {
    let context = egui::Context::default();
    let mut output = context.run_ui(egui::RawInput::default(), |context| {
        egui::CentralPanel::default().show(context, |ui| {
            super::paint_lead(
                ui,
                status,
                payload,
                super::LeadState {
                    checking_readiness: status == WorkStatus::InProgress && !confirmed,
                    review_unable: false,
                    review_failed,
                    confirmed,
                    approval_state_unknown: false,
                },
            );
        });
    });
    let rendered = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    output.textures_delta.clear();
    rendered
}

pub(super) fn unready_interview() -> PlanConfirmationV1 {
    PlanConfirmationV1 {
        schema_version: 1,
        feature_uid: "feature-uid".into(),
        snapshot_content_hash: "a".repeat(64),
        snapshot_spec_revision: "3".into(),
        pin_is_published: false,
        ready: false,
        cause: Some(PlanNotReadyCause::InterviewNeeded),
        blockers: vec![],
        evaluation_prompted_for: None,
        interview_refresh: None,
        readiness_refresh: None,
        announced_ready: None,
        evaluated_at_unix_ms: 0,
    }
}

/// Production render boundary: verifies headings and explanatory copy for a
/// transient in-progress status against durable readiness and approval state.
/// A data-only test cannot detect misleading Task Details text. Uses one
/// headless egui frame with synthetic state and no external dependencies.
#[test]
fn transient_busy_does_not_render_approval_or_review_before_confirmation() {
    let payload = unready_interview();
    let status = super::display_status(WorkStatus::InProgress, &payload, false);
    assert_eq!(status, WorkStatus::NeedsAttention);
    let rendered = rendered_lead(status, &payload);
    assert!(
        rendered
            .iter()
            .any(|text| text == "This plan needs input before approval")
    );
    assert!(
        rendered
            .iter()
            .any(|text| text.contains("reconciling the feature brief"))
    );
    assert!(
        !rendered
            .iter()
            .any(|text| text.contains("approval is recorded"))
    );
    assert!(
        !rendered
            .iter()
            .any(|text| text.contains("finishing the independent review"))
    );
}

/// Production stage projection: a saved confirmation cannot override durable
/// readiness blockers, even while reconciliation briefly reports busy.
#[test]
fn confirmed_blocked_plan_keeps_needs_attention_stage() {
    let payload = unready_interview();
    let status = super::display_status(WorkStatus::InProgress, &payload, false);
    assert_eq!(status, WorkStatus::NeedsAttention);
    let rendered = rendered_lead_with_flags(status, &payload, false, true);
    assert!(
        rendered
            .iter()
            .any(|text| text == "Confirmed plan has readiness blockers")
    );
    assert!(
        rendered
            .iter()
            .any(|text| text.contains("plan is confirmed"))
    );
    assert!(
        !rendered
            .iter()
            .any(|text| text.contains("Nothing is approved"))
    );
    assert!(
        !rendered
            .iter()
            .any(|text| text.contains("independent review"))
    );
}

/// Production render boundary: confirms the established post-consent copy is
/// retained. Same synthetic egui setup; no external dependencies.
#[test]
fn confirmed_plan_keeps_independent_review_copy() {
    let mut payload = unready_interview();
    payload.ready = true;
    payload.cause = None;
    let status = super::display_status(WorkStatus::InProgress, &payload, false);
    let rendered = rendered_lead_with_flags(status, &payload, false, true);
    assert!(
        rendered
            .iter()
            .any(|text| text == "Kool.ad/e is finishing the independent review")
    );
    assert!(
        rendered
            .iter()
            .any(|text| text.contains("Your approval is recorded"))
    );
}

/// A recorded failed review verdict is terminal for the running projection;
/// the UI must not call it an active review.
#[test]
fn confirmed_plan_with_review_receipt_is_not_projected_as_running() {
    let mut payload = unready_interview();
    payload.ready = true;
    payload.cause = None;
    let status = super::display_status(WorkStatus::InProgress, &payload, true);
    assert_eq!(status, WorkStatus::NeedsAttention);
    let rendered = rendered_lead(status, &payload);
    assert!(
        !rendered
            .iter()
            .any(|text| text.contains("finishing the independent review"))
    );
    let failed_copy = rendered_lead_with_flags(status, &payload, true, true);
    assert!(
        failed_copy
            .iter()
            .any(|text| text == "Independent review found issues")
    );
    assert!(
        failed_copy
            .iter()
            .any(|text| text.contains("plan is confirmed"))
    );
}

/// A missing matching confirmation cannot be displayed as active review.
#[test]
fn stale_confirmation_does_not_claim_independent_review_is_running() {
    let mut payload = unready_interview();
    payload.ready = true;
    payload.cause = None;
    let status = super::display_status(WorkStatus::InProgress, &payload, false);
    assert_eq!(status, WorkStatus::InProgress);
    let rendered = rendered_lead(status, &payload);
    assert!(rendered.iter().any(|text| text == "Nothing is approved"));
    assert!(
        !rendered
            .iter()
            .any(|text| text.contains("independent review is running"))
    );
    assert!(!rendered.iter().any(|text| text.contains("plan is ready")));
}

mod full_painter;
