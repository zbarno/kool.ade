//! Painter for the canonical "Review and approve plan" card.
//!
//! Primary question first: what does the person need to decide or do. The
//! typed decision actions come from `feature_approval` state (never assistant
//! prose); the immutable plan snapshot and technical provenance sit behind
//! progressive disclosure.

mod decision;
mod ownership_recovery;
mod planner_reference;
mod presentation;
#[cfg(test)]
mod tests;

use crate::core::planning_work::WorkStatus;
use crate::ui::Surface;
use presentation::{LeadState, display_status, paint_lead, short, technical_lines};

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
    planner_reference::paint(ui, surface, work, board);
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
    let action = decision::matching_action(surface, work, payload);
    let confirmed = action.as_ref().is_some_and(|action| action.user_confirmed);
    let review_unable = confirmed && decision::review_unable_action(surface, work, payload);
    let review_failed = confirmed
        && action.as_ref().is_some_and(|action| {
            action.review_verdict.as_ref().is_some_and(|verdict| {
                verdict.subject_hash == payload.snapshot_content_hash && !verdict.pass
            })
        });
    let review_passed = confirmed
        && action.as_ref().is_some_and(|action| {
            action.review_verdict.as_ref().is_some_and(|verdict| {
                verdict.subject_hash == payload.snapshot_content_hash
                    && verdict.pass
                    && verdict.outcome
                        == Some(crate::harness::prompt_catalog::ReviewOutcomeV1::Pass)
            })
        });
    let review_blocked = review_failed || review_unable;
    let stale_verdict = confirmed
        && action.as_ref().is_some_and(|action| {
            action
                .review_verdict
                .as_ref()
                .is_some_and(|verdict| verdict.subject_hash != payload.snapshot_content_hash)
        });
    let approval_state_unknown =
        work.status == WorkStatus::InProgress && (action.is_none() || stale_verdict);
    let display_status = if work.status == WorkStatus::InProgress && review_passed {
        WorkStatus::Done
    } else {
        display_status(work.status, payload, review_blocked)
    };
    let checking_readiness = work.status == WorkStatus::InProgress
        && !confirmed
        && !approval_state_unknown
        && display_status == WorkStatus::InProgress;
    paint_lead(
        ui,
        display_status,
        payload,
        LeadState {
            checking_readiness,
            review_unable,
            review_failed,
            confirmed,
            approval_state_unknown,
        },
    );
    if !review_unable && !approval_state_unknown {
        ui.label(crate::ui::layout::task_details::action::concise_detail(
            &work.detail,
        ));
    }
    ui.add_space(theme::spacing::M);

    match display_status {
        WorkStatus::InReview => {
            decision::paint_decide_area(ui, surface, work, payload);
            decision::paint_snapshot_preview(ui, surface, work);
        }
        WorkStatus::InProgress if checking_readiness || approval_state_unknown => {}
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
