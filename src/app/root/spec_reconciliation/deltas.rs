use crate::core::lifecycle::{LifecycleStore, SpecDeltaClassificationV1, SpecDeltaRecordV1};
use crate::harness::prompt_catalog::{ApprovalEffect, DeltaClassification, SpecDeltaV1};
pub(in crate::app::root) fn map_deltas(
    proposal: &SpecDeltaV1,
    affected_task_ids: &[String],
    event_uid: &str,
    already_approved: bool,
    lifecycle: &LifecycleStore<'_>,
    feature_uid: &str,
    planning_store: &crate::artifacts::planning_store::PlanningStore,
) -> Result<Vec<SpecDeltaRecordV1>, String> {
    proposal
        .deltas
        .iter()
        .map(|delta| {
            let followup_ids = delta
                .followup_task_ids
                .iter()
                .map(|uid| {
                    uuid::Uuid::parse_str(uid)
                        .map(|uid| uid.hyphenated().to_string())
                        .map_err(|_| format!("follow-up reference {} is not a task UUID", uid))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let (old_target, proposed_target, observed_current) = match &delta.classification {
                DeltaClassification::CurrentTruth => {
                    (Some(delta.old.clone()), None, Some(delta.new.clone()))
                }
                DeltaClassification::FutureTarget => {
                    (Some(delta.old.clone()), Some(delta.new.clone()), None)
                }
                DeltaClassification::Documentation => {
                    (Some(delta.old.clone()), Some(delta.new.clone()), None)
                }
            };
            let classification = match &delta.classification {
                DeltaClassification::CurrentTruth => SpecDeltaClassificationV1::Implementation,
                DeltaClassification::FutureTarget => SpecDeltaClassificationV1::UserDecision,
                DeltaClassification::Documentation => SpecDeltaClassificationV1::Documentation,
            };
            let decision_refs = lifecycle
                .requirement_decision_refs(feature_uid, &delta.requirement_id, affected_task_ids)
                .map_err(|error| error.to_string())?;
            Ok(SpecDeltaRecordV1 {
                requirement_id: delta.requirement_id.clone(),
                event_id: event_uid.to_owned(),
                old_target,
                proposed_target,
                observed_current,
                classification,
                evidence_refs: delta.evidence.clone(),
                decision_refs,
                test_refs: crate::core::planning::QuestionStore::new(planning_store)
                    .load_readiness(feature_uid)
                    .map_err(|error| error.to_string())?
                    .map(|(readiness, _)| {
                        readiness
                            .acceptance_tests
                            .into_iter()
                            .filter(|test| test.requirement_id == delta.requirement_id)
                            .map(|test| test.test_ref)
                            .collect()
                    })
                    .unwrap_or_default(),
                affected_task_ids: affected_task_ids.to_vec(),
                needs_user_reapproval: !already_approved
                    && matches!(&delta.approval_effect, ApprovalEffect::RequiresUserApproval),
                followup_ids,
                operator_decision: None,
            })
        })
        .collect()
}
