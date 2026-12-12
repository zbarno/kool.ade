//! Painter for the canonical "Review and approve plan" card.
//!
//! Primary question first: what does the person need to decide or do. The
//! typed decision actions come from `feature_approval` state (never assistant
//! prose); the immutable plan snapshot and technical provenance sit behind
//! progressive disclosure.

mod decision;
mod ownership_recovery;

use crate::core::planning_work::{PlanConfirmationV1, WorkStatus};
use crate::ui::Surface;

pub(super) fn review_unable_action_for(
    surface: &dyn Surface,
    work: &crate::core::planning_work::Work,
) -> bool {
    work.plan_confirmation
        .as_ref()
        .is_some_and(|payload| decision::review_unable_action(surface, work, payload))
}

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &mut dyn Surface,
    work: &crate::core::planning_work::Work,
    planning: &[crate::core::planning_work::Work],
    board: &crate::ui::planning_board::ViewModel,
) -> bool {
    use crate::ui::theme;
    let Some(payload) = work.plan_confirmation.as_ref() else {
        return false;
    };
    paint_planner_reference(ui, surface, work, board);
    if payload.cause
        != Some(crate::core::planning_work::PlanNotReadyCause::AmbiguousTaskIntentOwnership)
        && let Some(action) = decision::matching_action(surface, work, payload)
        && action.user_confirmed
        && action.review_verdict.is_none()
        && let Some(snapshot) = &action.plan_snapshot
        && snapshot.author_run_id.is_none()
    {
        ui.heading("Independent review needs the plan author");
        ui.label(theme::helper_text(
            "The saved plan has no author run attached. Generate a fresh comparison, then choose and confirm the plan to review.",
        ));
        if action
            .plan_comparison
            .as_ref()
            .is_some_and(|comparison| comparison.selected_plan.is_none())
        {
            decision::paint_decide_area(ui, surface, work, payload);
        } else if ui
            .add_enabled(
                !surface.conversation_busy(),
                egui::Button::new("Generate a fresh plan comparison"),
            )
            .clicked()
        {
            surface.dispatch(crate::ui::ApplicationCommand::CompareFeaturePlans { id: action.id });
        }
        return true;
    }
    let review_unable = work.status == WorkStatus::NeedsAttention
        && decision::review_unable_action(surface, work, payload);
    let checking_readiness = work.status == WorkStatus::InProgress
        && !decision::matching_action(surface, work, payload)
            .is_some_and(|action| action.user_confirmed);
    ui.heading(if checking_readiness {
        "Preparing the plan for review".into()
    } else if review_unable {
        "Plan review is paused".into()
    } else {
        lead_heading(work.status)
    });
    ui.label(theme::helper_text(if checking_readiness {
        "Kool.ad/e is checking the current plan. The result will appear on this card."
    } else if review_unable {
        "Your approved plan is unchanged. Task creation is paused until a complete review is recorded."
    } else {
        lead_blurb(work, payload)
    }));
    if !review_unable {
        ui.label(crate::ui::layout::task_details::action::concise_detail(
            &work.detail,
        ));
    }
    ui.add_space(theme::spacing::M);

    match work.status {
        WorkStatus::InReview => {
            decision::paint_decide_area(ui, surface, work, payload);
            decision::paint_snapshot_preview(ui, surface, work);
        }
        WorkStatus::InProgress if checking_readiness => {}
        WorkStatus::InProgress => {
            ui.label(theme::section_heading("In progress"));
            ui.label(theme::helper_text(
                "Independent plan review is running. Its result lands on this card; nothing else is needed from you meanwhile.",
            ));
        }
        WorkStatus::NeedsAttention => {
            if ownership_recovery::paint(ui, surface, work, payload, planning) {
            } else if payload.cause
                == Some(crate::core::planning_work::PlanNotReadyCause::InterviewNeeded)
            {
                if payload.interview_refresh.is_some() {
                    ui.label("Waiting for coding tool verification.");
                } else if payload.evaluation_prompted_for.is_some()
                    && ui
                        .add_enabled(
                            !surface.conversation_busy(),
                            egui::Button::new("Retry feature brief"),
                        )
                        .clicked()
                {
                    surface.dispatch(crate::ui::ApplicationCommand::RetryPlanReadiness {
                        work_key: work.key.clone(),
                        snapshot_hash: payload.snapshot_content_hash.clone(),
                    });
                }
            } else if !decision::paint_review_attention(ui, surface, work, payload) {
                for blocker in &payload.blockers {
                    ui.label(blocker);
                }
                let retryable_assessment = matches!(
                    payload.cause,
                    Some(
                        crate::core::planning_work::PlanNotReadyCause::AssessmentNeeded
                            | crate::core::planning_work::PlanNotReadyCause::RequirementsOutstanding
                    )
                ) && payload.evaluation_prompted_for.as_deref()
                    == Some(payload.snapshot_spec_revision.as_str());
                if retryable_assessment
                    && ui
                        .add_enabled(
                            !surface.conversation_busy(),
                            egui::Button::new("Retry readiness check"),
                        )
                        .clicked()
                {
                    surface.dispatch(crate::ui::ApplicationCommand::RetryPlanReadiness {
                        work_key: work.key.clone(),
                        snapshot_hash: payload.snapshot_content_hash.clone(),
                    });
                }
                ui.label(theme::section_heading("What you can do"));
                ui.label(theme::helper_text(
                    "Answer the questions below or ask Kool.ad/e to refine the plan. Approval is never assumed while anything is outstanding.",
                ));
                super::decision::free_text(ui, surface, &work.key);
            }
        }
        WorkStatus::Done => {
            ui.label(theme::section_heading("Outcome"));
            ui.label(theme::helper_text(
                "This card reached its terminal state. The typed approval receipt, readiness assessment, and review verdict remain auditable on this card’s TaskIntent.",
            ));
        }
        WorkStatus::Todo => {}
    }

    ui.add_space(theme::spacing::S);
    ui.label(theme::metadata_text(format!(
        "{} · plan fingerprint {}",
        work.kind.label(),
        short(&payload.snapshot_content_hash)
    )));
    ui.collapsing("Technical provenance (advanced)", |ui| {
        for line in technical_lines(payload) {
            ui.label(line);
        }
    });
    true
}

fn paint_planner_reference(
    ui: &mut egui::Ui,
    surface: &mut dyn Surface,
    work: &crate::core::planning_work::Work,
    board: &crate::ui::planning_board::ViewModel,
) {
    let Some(card) = board.planner_references.get(&work.key) else {
        return;
    };
    ui.collapsing("Imported Planner reference", |ui| {
        ui.label("Choose one imported text file to make available to Planner for this exact plan and repository revision.");
        if !card.supported {
            ui.colored_label(crate::ui::theme::WARNING, "Private Planner references are available on Linux hosts with a supported local runtime.");
            return;
        }
        if let Some(error) = &card.error {
            ui.colored_label(crate::ui::theme::WARNING, error);
        }
        if let Some(selected) = &card.selected {
            ui.horizontal(|ui| {
                ui.label(format!(
                    "Selected · {} · {} bytes · SHA-256 {}",
                    selected.relative_path,
                    selected.byte_len,
                    selected.sha256.chars().take(12).collect::<String>()
                ));
                if ui.button("Remove").clicked() {
                    surface.dispatch(crate::ui::ApplicationCommand::ClearPlannerReference {
                        work_key: card.work_key.clone(),
                        expected_revision: card.expected_revision.clone(),
                    });
                }
            });
        } else if card.error.is_none() {
            ui.label("No imported text file is selected for this plan.");
        }
        for (path, bytes) in card.imports.iter().take(5) {
            ui.horizontal(|ui| {
                ui.label(format!("{path} · {bytes} bytes"));
                if card.selected.as_ref().is_none_or(|item| item.relative_path != *path)
                    && ui
                        .add_enabled(card.error.is_none(), egui::Button::new("Select"))
                        .clicked()
                {
                    surface.dispatch(crate::ui::ApplicationCommand::SelectPlannerReference {
                        work_key: card.work_key.clone(),
                        relative_path: path.clone(),
                        expected_revision: card.expected_revision.clone(),
                    });
                }
            });
        }
        if card.imports.len() > 5 {
            ui.weak(format!("{} more imports hidden", card.imports.len() - 5));
        } else if card.imports.is_empty() && card.error.is_none() {
            ui.weak("Import a text document from Project settings first.");
        }
    });
}

fn short(hash: &str) -> String {
    hash.chars().take(12).collect()
}

fn lead_heading(status: WorkStatus) -> String {
    match status {
        WorkStatus::InReview => "A decision is ready when you are".into(),
        WorkStatus::NeedsAttention => "This plan needs input before approval".into(),
        WorkStatus::InProgress => "Kool.ad/e is finishing the independent review".into(),
        WorkStatus::Done => "Plan review complete".into(),
        WorkStatus::Todo => "Awaiting review preparation".into(),
    }
}

fn lead_blurb(
    work: &crate::core::planning_work::Work,
    payload: &PlanConfirmationV1,
) -> &'static str {
    match work.status {
        WorkStatus::InReview if payload.ready => {
            "The plan is complete and its snapshot is shown below. Approve to authorize independent review and continued work, or request changes — neither happens on your behalf."
        }
        WorkStatus::InReview => {
            "The plan changed since your last decision. Review the new version and decide again."
        }
        WorkStatus::NeedsAttention => {
            "Unresolved items are listed above. Nothing is approved until you confirm the plan yourself."
        }
        WorkStatus::InProgress => {
            "Your approval is recorded. Waiting on the independent plan review."
        }
        WorkStatus::Done => "See the outcome below.",
        WorkStatus::Todo => "Preparing the plan for review.",
    }
}

fn technical_lines(payload: &PlanConfirmationV1) -> Vec<String> {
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
