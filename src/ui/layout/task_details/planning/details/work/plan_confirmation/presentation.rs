use crate::core::planning_work::{PlanConfirmationV1, WorkStatus};

pub(super) fn display_status(
    status: WorkStatus,
    payload: &PlanConfirmationV1,
    review_blocked: bool,
) -> WorkStatus {
    if status == WorkStatus::InProgress
        && (!payload.ready || payload.cause.is_some() || review_blocked)
    {
        WorkStatus::NeedsAttention
    } else {
        status
    }
}

#[derive(Clone, Copy)]
pub(super) struct LeadState {
    pub(super) checking_readiness: bool,
    pub(super) review_unable: bool,
    pub(super) review_failed: bool,
    pub(super) confirmed: bool,
    pub(super) approval_state_unknown: bool,
}

pub(super) fn paint_lead(
    ui: &mut egui::Ui,
    status: WorkStatus,
    payload: &PlanConfirmationV1,
    state: LeadState,
) {
    use crate::ui::theme;
    ui.heading(if state.checking_readiness {
        "Nothing is approved".into()
    } else if state.review_unable {
        "Plan review is paused".into()
    } else if state.review_failed {
        "Independent review found issues".into()
    } else if state.approval_state_unknown {
        "Plan status unavailable".into()
    } else {
        lead_heading(status, state.confirmed)
    });
    ui.label(theme::helper_text(if state.checking_readiness {
        "Independent review and task creation have not been authorized. Confirm the current plan to continue."
    } else if state.review_unable {
        "Your approved plan is unchanged. Task creation is paused until a complete review is recorded."
    } else if state.review_failed {
        "Your plan is confirmed, but independent review found issues. Resolve them before continuing."
    } else if state.approval_state_unknown {
        "Approval and review details are unavailable for this plan."
    } else {
        lead_blurb(status, payload, state.confirmed)
    }));
}

pub(super) fn short(hash: &str) -> String {
    hash.chars().take(12).collect()
}

pub(super) fn lead_heading(status: WorkStatus, confirmed: bool) -> String {
    match status {
        WorkStatus::InReview => "A decision is ready when you are".into(),
        WorkStatus::NeedsAttention if confirmed => "Confirmed plan has readiness blockers".into(),
        WorkStatus::NeedsAttention => "This plan needs input before approval".into(),
        WorkStatus::InProgress => "Kool.ad/e is finishing the independent review".into(),
        WorkStatus::Done => "Plan review complete".into(),
        WorkStatus::Todo => "Awaiting review preparation".into(),
    }
}

pub(super) fn lead_blurb(
    status: WorkStatus,
    payload: &PlanConfirmationV1,
    confirmed: bool,
) -> &'static str {
    match status {
        WorkStatus::InReview if payload.ready => {
            "The plan is complete and its snapshot is shown below. Approve to authorize independent review and continued work, or request changes — neither happens on your behalf."
        }
        WorkStatus::InReview => {
            "The plan changed since your last decision. Review the new version and decide again."
        }
        WorkStatus::NeedsAttention if confirmed => {
            "Your plan is confirmed, but readiness blockers remain. Resolve them before review can continue."
        }
        WorkStatus::NeedsAttention => match payload.cause {
            Some(crate::core::planning_work::PlanNotReadyCause::InterviewNeeded) => {
                "Kool.ad/e is reconciling the feature brief. Nothing is approved until you confirm the plan yourself."
            }
            _ => {
                "Unresolved items are listed above. Nothing is approved until you confirm the plan yourself."
            }
        },
        WorkStatus::InProgress => {
            "Your approval is recorded. Waiting on the independent plan review."
        }
        WorkStatus::Done => "See the outcome below.",
        WorkStatus::Todo => "Preparing the plan for review.",
    }
}

pub(super) fn technical_lines(payload: &PlanConfirmationV1) -> Vec<String> {
    vec![
        format!("Feature binding: {}", payload.feature_uid),
        format!("Snapshot content hash: {}", payload.snapshot_content_hash),
        format!("Specification revision: {}", payload.snapshot_spec_revision),
        format!(
            "Published document: {}",
            if payload.pin_is_published { "yes" } else { "still an editable draft" }
        ),
        format!(
            "Readiness: {} ({})",
            payload.ready,
            match &payload.cause {
                None => "assessed".to_owned(),
                Some(crate::core::planning_work::PlanNotReadyCause::OpenFeatureQuestions) =>
                    "awaiting feature question resolution".to_owned(),
                Some(crate::core::planning_work::PlanNotReadyCause::InterviewNeeded) =>
                    "awaiting feature brief reconciliation".to_owned(),
                Some(crate::core::planning_work::PlanNotReadyCause::AssessmentNeeded) =>
                    "awaiting a readiness assessment".to_owned(),
                Some(crate::core::planning_work::PlanNotReadyCause::RequirementsOutstanding) =>
                    "outstanding requirements remain".to_owned(),
                Some(crate::core::planning_work::PlanNotReadyCause::MalformedDocument) =>
                    "the plan document could not be parsed".to_owned(),
                Some(crate::core::planning_work::PlanNotReadyCause::AmbiguousTaskIntentOwnership) =>
                    "multiple TaskIntent roots claim this feature".to_owned(),
            }
        ),
        "Receipts: user confirmation, readiness assessment, and review verdict are read from durable typed state — never inferred from chat text.".to_owned(),
    ]
}
