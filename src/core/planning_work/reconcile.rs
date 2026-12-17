use super::{Work, WorkKind, WorkStatus};
use crate::core::executable_workflow::PlanningStage;

pub(crate) const DECOMPOSITION_DETAIL: &str =
    "Follow the Generate tasks card for specification publication and task generation.";
const COMPLETED_RESULT: &str = "The task already has a completed result.";
use crate::{core::state::PlannerState, domain::ChangeStatus};

/// Select the settled board status for a planning turn that just completed.
pub fn completed_turn_status(
    kind: WorkKind,
    has_feature: bool,
    needs_input: bool,
    task_batch_created: bool,
    will_continue: bool,
) -> WorkStatus {
    if kind == WorkKind::TaskGeneration {
        if task_batch_created {
            WorkStatus::Done
        } else if needs_input {
            WorkStatus::NeedsAttention
        } else if will_continue {
            WorkStatus::InProgress
        } else {
            WorkStatus::NeedsAttention
        }
    } else if needs_input {
        WorkStatus::NeedsAttention
    } else if has_feature {
        WorkStatus::InReview
    } else {
        WorkStatus::Done
    }
}

/// Move persisted planning work out of In Progress when no live turn owns it.
/// Results are the user-visible summaries that the project manager can report.
pub fn reconcile_inactive(
    state: &PlannerState,
    work: &mut [Work],
    active_key: Option<&str>,
) -> Vec<String> {
    reconcile_inactive_excluding(state, work, active_key, &Default::default())
}

pub fn reconcile_inactive_excluding(
    state: &PlannerState,
    work: &mut [Work],
    active_key: Option<&str>,
    excluded_uids: &std::collections::BTreeSet<String>,
) -> Vec<String> {
    let mut changes = Vec::new();
    for item in work.iter_mut().filter(|item| {
        Some(item.key.as_str()) != active_key
            && !excluded_uids.contains(&item.uid)
            // Plan-confirmation cards own their lifecycle exclusively;
            // reconcile_plan_confirmation is the only writer of their status.
            && item.kind != WorkKind::PlanConfirmation
            // Manager code-review repairs are reconciled only by the scoped
            // repair lifecycle after an independently validated fresh receipt.
            && !item.code_review_disposition.as_ref().is_some_and(|disposition| {
                disposition.status == super::CodeReviewDispositionStatusV1::AssignedRepair
            })
    }) {
        if let Some(binding) = &item.planning_workflow
            && binding.stage != PlanningStage::Finished
        {
            // Older reconnects could mark an approved plan done while its
            // implementation was still waiting for native task generation.
            if binding.stage == PlanningStage::Decomposing
                && item.status == WorkStatus::Done
                && item.detail == COMPLETED_RESULT
                && item.task_intent_archived_at_ms.is_none()
            {
                item.status = WorkStatus::InProgress;
                item.detail = DECOMPOSITION_DETAIL.into();
                changes.push(format!("{} → {}", item.title, status_label(item.status)));
            }
            continue;
        }
        if item.status != WorkStatus::InProgress {
            continue;
        }
        let next = inactive_status(state, item);
        item.status = next;
        item.detail = match next {
            WorkStatus::Done => COMPLETED_RESULT.into(),
            WorkStatus::InReview => {
                "Planning produced a draft specification. Review it or continue planning if it needs more detail.".into()
            }
            WorkStatus::NeedsAttention if item.kind == WorkKind::TaskGeneration => {
                "Task generation stopped before creating stories. Use Generate tasks to retry.".into()
            }
            WorkStatus::NeedsAttention => {
                "The previous planning turn ended without a final result. Continue this task in its conversation.".into()
            }
            WorkStatus::Todo | WorkStatus::InProgress => continue,
        };
        changes.push(format!("{} → {}", item.title, status_label(next)));
    }
    changes
}

fn inactive_status(state: &PlannerState, work: &Work) -> WorkStatus {
    let feature = state.active_features.iter().find_map(|(id, body)| {
        let metadata = crate::domain::ChangeMetadata::require_markdown(body).ok()?;
        super::belongs_to_feature(work, id, Some(&metadata.uid)).then_some((
            id.as_str(),
            body.as_str(),
            metadata.status,
        ))
    });

    if work.kind == WorkKind::TaskGeneration {
        return if feature.is_some_and(|(id, body, _)| has_task_batch(state, id, body)) {
            WorkStatus::Done
        } else {
            WorkStatus::NeedsAttention
        };
    }

    let Some((id, _body, status)) = feature else {
        return WorkStatus::NeedsAttention;
    };
    let approved =
        crate::core::workflow::feature_approved(&state.planning_store, &state.workflow, id);
    match status {
        ChangeStatus::Draft | ChangeStatus::Ready if approved => WorkStatus::Done,
        ChangeStatus::Draft | ChangeStatus::Ready => WorkStatus::InReview,
        ChangeStatus::Implementing => WorkStatus::InProgress,
        ChangeStatus::Reconciliation => WorkStatus::NeedsAttention,
        ChangeStatus::Implemented | ChangeStatus::Abandoned => WorkStatus::Done,
    }
}

fn has_task_batch(state: &PlannerState, feature_id: &str, feature: &str) -> bool {
    let title = feature
        .lines()
        .next()
        .unwrap_or_default()
        .trim_start_matches('#')
        .split_once(':')
        .map(|(_, title)| title.trim());
    state.workflow.task_batches.iter().any(|batch| {
        batch.identity.as_ref().is_some_and(|identity| {
            state.active_features.iter().any(|(id, body)| {
                id == feature_id
                    && crate::domain::ArtifactIdentity::from_markdown(body)
                        .ok()
                        .flatten()
                        .is_some_and(|current| current.uid == identity.uid)
            })
        }) || crate::core::workflow::feature_ids_in(&batch.feature)
            .iter()
            .any(|id| id == feature_id)
            || title.is_some_and(|title| batch.feature.eq_ignore_ascii_case(title))
    })
}

fn status_label(status: WorkStatus) -> &'static str {
    match status {
        WorkStatus::Todo => "To do",
        WorkStatus::InProgress => "In Progress",
        WorkStatus::InReview => "In Review",
        WorkStatus::NeedsAttention => "Needs Attention",
        WorkStatus::Done => "Done",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completed_planning_turns_leave_in_progress_only_for_generation_continuation() {
        assert_eq!(
            completed_turn_status(WorkKind::Feature, true, false, false, false),
            WorkStatus::InReview
        );
        assert_eq!(
            completed_turn_status(WorkKind::Question, false, false, false, false),
            WorkStatus::Done
        );
        assert_eq!(
            completed_turn_status(WorkKind::Feature, true, true, false, false),
            WorkStatus::NeedsAttention
        );
        assert_eq!(
            completed_turn_status(WorkKind::TaskGeneration, true, false, false, true),
            WorkStatus::InProgress
        );
        assert_eq!(
            completed_turn_status(WorkKind::TaskGeneration, true, false, true, false),
            WorkStatus::Done
        );
        assert_eq!(
            completed_turn_status(WorkKind::TaskGeneration, true, false, false, false),
            WorkStatus::NeedsAttention
        );
    }

    #[test]
    fn generic_planning_reconciliation_does_not_own_assigned_code_review_repairs() {
        let root = std::env::temp_dir().join(format!(
            "koolade_repair_reconcile_{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(&root)
                .status()
                .unwrap()
                .success()
        );
        let state = PlannerState::load(&root).unwrap();
        let mut repair = Work::new(
            "repair:assigned".into(),
            "Repair finding".into(),
            "Repair finding".into(),
            "Assigned".into(),
        );
        repair.kind = WorkKind::CodeReviewDisposition;
        repair.status = WorkStatus::InProgress;
        repair.code_review_disposition = Some(super::super::CodeReviewFindingDispositionV1 {
            finding_id: "finding-1".into(),
            subject_hash: "a".repeat(64),
            scope: Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking),
            finding_fingerprint: Some("b".repeat(64)),
            occurrence_count: 1,
            arbitration_attempts: 0,
            status: super::super::CodeReviewDispositionStatusV1::AssignedRepair,
            decision_reason: "Repair this exact validated blocking finding.".into(),
            owner_work_id: repair.uid.clone(),
            evidence_ref: "code-review-finding:0123456789abcdef01234567".into(),
            receipt_binding: Some("c".repeat(64)),
        });

        assert!(reconcile_inactive(&state, std::slice::from_mut(&mut repair), None).is_empty());
        assert_eq!(repair.status, WorkStatus::InProgress);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn inactive_feature_moves_to_review_and_interrupted_work_needs_attention() {
        let root = std::env::temp_dir().join(format!(
            "koolade_stale_planning_{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(&root)
                .status()
                .unwrap()
                .success()
        );
        let mut state = PlannerState::load(&root).unwrap();
        let markdown = crate::domain::ArtifactIdentity::preserve_markdown(
            "# CHG-001: Example\n\n**Status:** Draft\n",
            None,
            "CHG-001",
            "Example",
        )
        .unwrap();
        let identity = crate::domain::ArtifactIdentity::from_markdown(&markdown)
            .unwrap()
            .unwrap();
        let feature = crate::domain::ChangeMetadata::write_markdown(
            &markdown,
            &identity,
            ChangeStatus::Draft,
        )
        .unwrap();
        state.active_features.push(("CHG-001".into(), feature));

        let mut feature_work = Work::new(
            "planning:feature".into(),
            "Plan Example".into(),
            "Plan Example".into(),
            "Planning in progress".into(),
        );
        feature_work.feature_id = Some("CHG-001".into());
        feature_work.feature_uid = Some(identity.uid.clone());
        let interrupted = Work::new(
            "planning:interrupted".into(),
            "Plan interrupted work".into(),
            "Plan interrupted work".into(),
            "Planning in progress".into(),
        );
        let active = Work::new(
            "planning:active".into(),
            "Plan active work".into(),
            "Plan active work".into(),
            "Planning in progress".into(),
        );
        let mut generated = Work::new(
            "workflow:new".into(),
            "Generated".into(),
            "Plan".into(),
            DECOMPOSITION_DETAIL.into(),
        );
        generated.planning_workflow = Some(crate::core::executable_workflow::PlanningBinding {
            approved_planning_run: None,
            pending_planning_run: None,
            prior_feature_uids: Default::default(),
            implementation_migration: None,
            pending_implementation_migration: None,
            execution: uuid::Uuid::new_v4(),
            stage: PlanningStage::Decomposing,
            template: crate::core::executable_workflow::PlanningTemplate::Feature,
            git_intent_revision: None,
        });
        let mut old = generated.clone();
        old.key = "workflow:older".into();
        old.uid = uuid::Uuid::new_v4().to_string();
        old.status = WorkStatus::Done;
        old.detail = COMPLETED_RESULT.into();
        let mut work = vec![feature_work, interrupted, active, generated, old];

        let changes = reconcile_inactive(&state, &mut work, Some("planning:active"));

        assert_eq!(changes.len(), 3);
        assert_eq!(work[0].status, WorkStatus::InReview);
        assert_eq!(work[1].status, WorkStatus::NeedsAttention);
        assert_eq!(work[2].status, WorkStatus::InProgress);
        assert_eq!(work[2].key, "planning:active");
        super::super::save(&state.planning_store, &work).unwrap();
        let persisted = super::super::load(&state.planning_store).unwrap();
        assert_eq!(persisted.len(), work.len());
        for item in &work {
            let saved = persisted
                .iter()
                .find(|saved| saved.uid == item.uid)
                .unwrap();
            assert_eq!(saved.status, item.status);
            assert_eq!(saved.detail, item.detail);
            assert_eq!(saved.planning_workflow, item.planning_workflow);
        }
        for item in &work[3..] {
            assert_eq!(item.status, WorkStatus::InProgress);
            assert_eq!(item.detail, DECOMPOSITION_DETAIL);
        }
        assert!(reconcile_inactive(&state, &mut work, Some("planning:active")).is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }
}
