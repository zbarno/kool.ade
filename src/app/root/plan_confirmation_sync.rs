//! Durable synchronization of the taskintent-owned plan-confirmation card.
//!
//! Thin application seam around the pure-core reconciler: protect work that
//! holds an in-flight turn, run the core pass, persist changes, and return
//! user-visible side effects (copy for the user, pending evaluation
//! requests) to the caller. Card state itself flows exclusively through
//! `core::planning_work::reconcile_plan_confirmation`; this module never
//! infers state from chat text or card counts.

use crate::app::session::Project;
use crate::core::planning_work::ReadinessEvaluationRequest;

#[cfg(test)]
#[path = "plan_confirmation_sync/tests.rs"]
mod tests;

pub(super) fn assessed_feature(
    state: &crate::core::state::PlannerState,
    card: &crate::core::planning_work::Work,
    feature_id: &str,
) -> Result<(String, String), String> {
    let payload = card
        .plan_confirmation
        .as_ref()
        .ok_or_else(|| "The plan review has no assessed snapshot.".to_owned())?;
    if payload.cause != Some(crate::core::planning_work::PlanNotReadyCause::InterviewNeeded) {
        return Err("The plan review no longer needs an interview.".into());
    }
    confirmation_feature(state, card, feature_id, &payload.snapshot_spec_revision)
}

/// Resolve the feature that owned this answer, including when another feature is open.
pub(super) fn confirmation_feature(
    state: &crate::core::state::PlannerState,
    card: &crate::core::planning_work::Work,
    feature_id: &str,
    answer_revision: &str,
) -> Result<(String, String), String> {
    let payload = card
        .plan_confirmation
        .as_ref()
        .ok_or_else(|| "The plan review has no assessed snapshot.".to_owned())?;
    let feature = state
        .active_features
        .iter()
        .find(|(id, _)| id == feature_id)
        .ok_or_else(|| "The assessed feature is no longer active.".to_owned())?;
    if card.feature_id.as_deref() != Some(feature_id)
        || card.feature_uid.as_ref() != Some(&payload.feature_uid)
        || payload.snapshot_spec_revision != answer_revision
        || super::planner_pass::spec_revision_for_markdown(
            &state.planning_store,
            &payload.feature_uid,
            feature_id,
            &feature.1,
        )? != payload.snapshot_spec_revision
    {
        return Err("The plan review no longer matches the assessed feature.".into());
    }
    Ok(feature.clone())
}

pub(crate) struct Effects {
    pub announcements: Vec<String>,
    pub evaluations_wanted: Vec<ReadinessEvaluationRequest>,
}

impl Effects {
    fn none() -> Self {
        Self {
            announcements: Vec::new(),
            evaluations_wanted: Vec::new(),
        }
    }
}

/// Busy work keys the reconciler must not mutate: anything holding an
/// in-flight turn (including a card-borne readiness evaluation).
fn busy_keys(project: &Project) -> std::collections::BTreeSet<String> {
    let mut busy: std::collections::BTreeSet<String> = project.task_turns.keys().cloned().collect();
    if let Some(key) = project.active_planning_work.clone() {
        busy.insert(key);
    }
    // Cancelled cards stay cancelled: the reconciler must never resurrect
    // operator-cancelled work.
    for work in &project.planning_work {
        if crate::persistence::cancelled_work::planning_work_is_cancelled(
            &project.cancelled_work,
            work,
        ) {
            busy.insert(work.key.clone());
        }
    }
    busy
}

#[cfg(test)]
pub(crate) fn sync(project: &mut Project) -> Effects {
    sync_with_prompt_claim(project, true)
}

/// Update the card and announce state changes without claiming the readiness
/// prompt. Used by result adoption; the periodic activity launcher claims it
/// when the single main-turn slot is available.
pub(crate) fn sync_for_announcement(project: &mut Project) -> Effects {
    sync_with_prompt_claim(project, false)
}

pub(crate) fn sync_with_prompt_claim(project: &mut Project, allow_prompt_claim: bool) -> Effects {
    sync_with_reconciler(
        project,
        allow_prompt_claim,
        |state, work, busy, allow_claim| {
            crate::core::planning_work::reconcile_with_prompt_claim(state, work, busy, allow_claim)
        },
    )
}

fn sync_with_reconciler(
    project: &mut Project,
    allow_prompt_claim: bool,
    reconcile: impl FnOnce(
        &crate::core::state::PlannerState,
        &mut Vec<crate::core::planning_work::Work>,
        &std::collections::BTreeSet<String>,
        bool,
    ) -> anyhow::Result<crate::core::planning_work::PlanConfirmationReport>,
) -> Effects {
    if project.activity.pending_planning_work
        && let Err(error) = project.save_planning_work()
    {
        return Effects {
            announcements: vec![format!(
                "Planning work is still waiting to be saved: {error}. Retrying shortly."
            )],
            evaluations_wanted: Vec::new(),
        };
    }
    let busy = busy_keys(project);
    let mut reconciled_work = project.planning_work.clone();
    let report = match reconcile(
        &project.state,
        &mut reconciled_work,
        &busy,
        allow_prompt_claim,
    ) {
        Ok(report) => {
            project.planning_work = reconciled_work;
            report
        }
        Err(_) => {
            // Fail closed: keep the existing card untouched and retry from
            // the next activity pass instead of making a silent no-op.
            project.activity.pending_planning_work = true;
            return Effects {
                announcements: vec![
                    "Couldn't refresh the plan review card from current evidence. The existing card is unchanged; Kool.ad/e will retry automatically.".into(),
                ],
                evaluations_wanted: Vec::new(),
            };
        }
    };
    if !report.changed {
        return Effects::none();
    }
    let mut effects = Effects {
        announcements: report
            .announcements
            .iter()
            .map(|notice| notice.excerpt.clone())
            .collect(),
        evaluations_wanted: report.evaluations_wanted,
    };
    if let Err(error) = project.save_planning_work() {
        // Retry machinery: mark dirty so the periodic reconcile retries.
        project.activity.pending_planning_work = true;
        // A failed save cannot consume a one-shot evaluation prompt. Keep the
        // claim unstamped so the next successful sync can persist it and emit
        // the request together.
        for evaluation in &effects.evaluations_wanted {
            if let Some(payload) = project
                .planning_work
                .iter_mut()
                .find(|work| work.key == evaluation.work_key)
                .and_then(|work| work.plan_confirmation.as_mut())
            {
                payload.evaluation_prompted_for = None;
            }
        }
        effects.announcements = vec![format!(
            "Couldn't save the plan review card: {error}. Retrying shortly."
        )];
        effects.evaluations_wanted.clear();
    }
    effects
}

pub(crate) fn prepare_interview(
    project: &mut crate::app::session::Project,
    work_key: &str,
    current: Option<crate::harness::CapabilityRefreshBindingV1>,
    blocked: Option<String>,
) -> Result<bool, String> {
    let payload = project
        .planning_work
        .iter_mut()
        .find(|card| card.key == work_key)
        .and_then(|card| card.plan_confirmation.as_mut())
        .ok_or_else(|| "The assessed plan card is no longer available.".to_owned())?;
    if let Some(expected) = payload.interview_refresh.take() {
        let same = current
            .as_ref()
            .is_some_and(|route| route.same_route(&expected));
        if let Err(error) = project.save_planning_work() {
            if let Some(payload) = project
                .planning_work
                .iter_mut()
                .find(|card| card.key == work_key)
                .and_then(|card| card.plan_confirmation.as_mut())
            {
                payload.interview_refresh = Some(expected);
            }
            return Err(error);
        }
        if !same {
            return Err("The coding tool or model changed during verification. Reassess the plan on its card.".into());
        }
        return blocked.map_or(Ok(true), Err);
    }
    if let Some(message) = blocked {
        let Some(route) = current.filter(|route| route.is_valid()) else {
            return Err(message);
        };
        payload.interview_refresh = Some(route);
        project.save_planning_work()?;
        return Ok(false);
    }
    Ok(true)
}

/// Re-arm the current readiness or feature brief request without changing
/// approval or publication state. Reconciliation claims the next dispatch.
pub(super) fn retry_readiness(project: &mut Project, key: &str, hash: &str) -> Result<(), String> {
    if project.active_turn.is_some()
        || project.activity.clarification_planner.is_some()
        || busy_keys(project).contains(key)
    {
        return Err("This plan card is busy or cancelled.".into());
    }
    let feature_uid = project
        .planning_work
        .iter()
        .find(|card| card.key == key)
        .and_then(|card| card.plan_confirmation.as_ref())
        .map(|payload| payload.feature_uid.as_str())
        .ok_or_else(|| "The plan review has no assessed snapshot.".to_owned())?;
    if project
        .planning_work
        .iter()
        .filter(|work| {
            work.parent_uid.is_none()
                && work.kind.starts_task_intent()
                && work.feature_uid.as_deref() == Some(feature_uid)
        })
        .count()
        > 1
    {
        return Err("Readiness retry is paused because multiple TaskIntent roots claim this feature. Resolve ownership on the canonical plan card first.".into());
    }
    let card = project
        .planning_work
        .iter_mut()
        .find(|card| card.key == key)
        .ok_or_else(|| "Reopen the plan card to retry readiness.".to_owned())?;
    let feature = card
        .feature_id
        .as_deref()
        .ok_or_else(|| "The plan card has no feature.".to_owned())?;
    let payload = card
        .plan_confirmation
        .as_ref()
        .ok_or_else(|| "The plan review has no assessed snapshot.".to_owned())?;
    use crate::core::planning_work::PlanNotReadyCause;
    if payload.snapshot_content_hash != hash
        || payload.ready
        || payload.interview_refresh.is_some()
        || !matches!(
            payload.cause,
            Some(
                PlanNotReadyCause::AssessmentNeeded
                    | PlanNotReadyCause::RequirementsOutstanding
                    | PlanNotReadyCause::InterviewNeeded
            )
        )
        || (payload.cause == Some(PlanNotReadyCause::RequirementsOutstanding)
            && payload.evaluation_prompted_for.as_deref()
                != Some(payload.snapshot_spec_revision.as_str()))
    {
        return Err("The plan card changed. Reopen it to see its current status.".into());
    }
    confirmation_feature(
        &project.state,
        card,
        feature,
        &payload.snapshot_spec_revision,
    )?;
    let payload = card
        .plan_confirmation
        .as_mut()
        .expect("current payload checked");
    if payload.evaluation_prompted_for.take().is_some() {
        project.save_planning_work()?;
    }
    Ok(())
}
