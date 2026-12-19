use serde::{Deserialize, Serialize};

use crate::core::lifecycle::types::{is_git_oid, is_sha256, is_uuid};

mod adoption;
mod dispatch;
mod eligibility;
mod escalation;
mod failed_checklist;
#[cfg(test)]
mod hash;
mod items;
mod validation;
pub(super) use failed_checklist::remediation_attempt_allowance;

/// Immutable authorization anchor for the single terminal corrective plan.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CorrectivePlanAnchorV1 {
    pub task_spec_sha256: String,
    pub prior_grant_decision_uid: String,
    pub prior_grant_sha256: String,
    pub review_history_sha256: String,
    pub review_history_revision: u64,
    pub plan_items_sha256: String,
}

/// One operator checklist item that the worker must address in order.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CorrectivePlanItemV1 {
    pub item_uid: String,
    pub instruction: String,
}

/// Persisted checklist and the exact rejected review from which it was adopted.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CorrectivePlanV1 {
    pub decision_uid: String,
    pub source_message_id: String,
    pub source_context_sha256: String,
    pub direction_sha256: String,
    pub task_spec_sha256: String,
    pub approved_plan_sha256: String,
    pub rejected_head_sha: String,
    pub rejected_diff_sha256: String,
    pub rejected_subject_sha256: String,
    pub rejected_receipt_uid: String,
    pub blocking_finding_ids: Vec<String>,
    pub prior_review_bindings: Vec<super::super::ConsolidatedRepairReviewBindingV1>,
    pub prior_grant: super::super::ConsolidatedRepairAuthorizationV1,
    pub items: Vec<CorrectivePlanItemV1>,
    /// One bounded record of checklist-specific recovery after the final
    /// changed-head review rejects the adopted plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_checklist: Option<Box<FailedChecklistRemediationV1>>,
}

/// Evidence that a new changed-head repair explicitly retested each failed
/// item from the exact prior corrective checklist.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FailedChecklistRemediationV1 {
    pub prior_plan: Box<CorrectivePlanV1>,
    pub prior_decision_uid: String,
    pub rejected_receipt_uid: String,
    pub rejected_head_sha: String,
    pub rejected_diff_sha256: String,
    pub rejected_subject_sha256: String,
    pub blocking_finding_ids: Vec<String>,
    /// Digest of the durable typed review receipt; the transaction verifies it.
    pub review_receipt_sha256: String,
    /// New operator direction; its checklist markers identify revised items.
    pub revised_decision_uid: String,
    pub revised_direction_text: String,
    /// Ordered immutable identity mapping for every revised checklist marker.
    pub prior_item_uids: Vec<String>,
    /// Exact set of prior checklist item indexes independently found to fail.
    pub failed_item_indexes: Vec<u8>,
    pub bindings: Vec<FailedChecklistFindingBindingV1>,
}

/// One exact failed prior checklist item / blocking finding association.
/// Finding IDs may repeat across different prior item indexes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FailedChecklistFindingBindingV1 {
    pub finding_id: String,
    pub prior_item_index: u8,
    pub prior_item_uid: String,
}

/// Transaction-validated evidence required to adopt a failed-checklist repair.
pub(in crate::core::lifecycle) struct FailedChecklistAdoptionEvidence<'a> {
    pub validated_failed_pairs: &'a [FailedChecklistFindingBindingV1],
    pub review_receipt_sha256: &'a str,
}

impl CorrectivePlanV1 {
    pub(super) fn well_formed(&self) -> bool {
        is_uuid(&self.decision_uid)
            && !self.source_message_id.trim().is_empty()
            && self.source_message_id.len() <= 128
            && !self.source_message_id.contains('\0')
            && is_sha256(&self.source_context_sha256)
            && is_sha256(&self.direction_sha256)
            && is_sha256(&self.task_spec_sha256)
            && is_sha256(&self.approved_plan_sha256)
            && is_git_oid(&self.rejected_head_sha)
            && is_sha256(&self.rejected_diff_sha256)
            && is_sha256(&self.rejected_subject_sha256)
            && is_uuid(&self.rejected_receipt_uid)
            && valid_ids(&self.blocking_finding_ids, 128)
            && (2..=12).contains(&self.items.len())
            && self.items.iter().all(|item| {
                is_uuid(&item.item_uid)
                    && !item.instruction.trim().is_empty()
                    && item.instruction.len() <= 2048
                    && !item.instruction.contains('\0')
            })
            && self.items.iter().enumerate().all(|(index, item)| {
                self.items[..index]
                    .iter()
                    .all(|prior| prior.item_uid != item.item_uid)
            })
            && self
                .failed_checklist
                .as_ref()
                .is_none_or(|failed| failed.well_formed())
    }
}

impl CorrectivePlanAnchorV1 {
    pub(super) fn well_formed(&self) -> bool {
        is_sha256(&self.task_spec_sha256)
            && is_uuid(&self.prior_grant_decision_uid)
            && is_sha256(&self.prior_grant_sha256)
            && is_sha256(&self.review_history_sha256)
            && self.review_history_revision > 0
            && is_sha256(&self.plan_items_sha256)
    }
}

/// Hash checklist items and, for a failed-checklist recovery, its exact
/// provenance so altered item-to-finding mappings invalidate the anchor.
pub fn plan_items_sha256(
    items: &[CorrectivePlanItemV1],
    failed_checklist: Option<&FailedChecklistRemediationV1>,
) -> Option<String> {
    match failed_checklist {
        Some(failed) => digest(&(items, failed)),
        None => digest(items),
    }
}

pub(crate) struct PriorGrantDecisionScope<'a> {
    pub(crate) task_uid: &'a str,
    pub(crate) intent_uid: &'a str,
    pub(crate) intent_cycle_uid: Option<&'a str>,
    pub(crate) feature_uid: &'a str,
    pub(crate) task_spec_sha256: &'a str,
    pub(crate) approved_plan_sha256: &'a str,
}

pub(crate) fn prior_grant_decision_matches(
    decision: &crate::core::planning_work::TaskDecisionRecordV1,
    grant: &super::ConsolidatedRepairAuthorizationV1,
    scope: &PriorGrantDecisionScope<'_>,
) -> bool {
    decision.validate().is_ok()
        && decision.task_uid == scope.task_uid
        && decision.task_intent_uid == scope.intent_uid
        && decision.task_intent_cycle_uid.as_deref() == scope.intent_cycle_uid
        && decision.feature_uid == scope.feature_uid
        && decision.task_spec_sha256 == scope.task_spec_sha256
        && decision.approved_plan_sha256 == scope.approved_plan_sha256
        && decision.created_revision == grant.direction_revision
        && decision.created_at_unix_ms == grant.direction_created_at_unix_ms
        && decision.source_message_id == grant.source_message_id
        && decision.source_context_sha256 == grant.source_context_sha256
        && decision.authorization_receipt.subject_sha256 == grant.direction_sha256
}

pub(super) fn valid_ids(ids: &[String], max: usize) -> bool {
    !ids.is_empty()
        && ids.len() <= max
        && ids
            .iter()
            .all(|id| !id.trim().is_empty() && id.len() <= 128 && !id.contains('\0'))
        && ids
            .iter()
            .enumerate()
            .all(|(index, id)| !ids[..index].contains(id))
}

pub(super) fn digest<T: Serialize + ?Sized>(value: &T) -> Option<String> {
    use sha2::Digest as _;
    serde_json::to_vec(value)
        .ok()
        .map(|bytes| format!("{:x}", sha2::Sha256::digest(bytes)))
}

#[cfg(test)]
mod prior_grant_tests {
    use super::{PriorGrantDecisionScope, prior_grant_decision_matches};
    use crate::core::lifecycle::ConsolidatedRepairAuthorizationV1;

    #[test]
    fn prior_decision_must_match_the_grants_revision_time_source_and_receipt_hash() {
        let decision = crate::core::implementation::repair_checklist::tests::direction(
            "earlier operator direction",
        );
        let grant = ConsolidatedRepairAuthorizationV1 {
            task_uid: decision.task_uid.clone(),
            approved_plan_sha256: decision.approved_plan_sha256.clone(),
            source_message_id: decision.source_message_id.clone(),
            source_context_sha256: decision.source_context_sha256.clone(),
            direction_decision_uid: decision.decision_uid.clone(),
            direction_revision: decision.created_revision,
            direction_created_at_unix_ms: decision.created_at_unix_ms,
            direction_sha256: decision.authorization_receipt.subject_sha256.clone(),
            review_receipt_uid: "00000000-0000-4000-8000-000000000015".into(),
            review_subject_sha256: "d".repeat(64),
            review_diff_sha256: "e".repeat(64),
            reviewed_head_sha: "f".repeat(40),
            blocking_finding_ids: vec!["finding-1".into()],
            authorized_at_revision: 1,
            consumed: true,
            prior_review_bindings: Vec::new(),
            corrective_plan: None,
        };
        let matches = |candidate: &crate::core::planning_work::TaskDecisionRecordV1| {
            prior_grant_decision_matches(
                candidate,
                &grant,
                &PriorGrantDecisionScope {
                    task_uid: &decision.task_uid,
                    intent_uid: &decision.task_intent_uid,
                    intent_cycle_uid: decision.task_intent_cycle_uid.as_deref(),
                    feature_uid: &decision.feature_uid,
                    task_spec_sha256: &decision.task_spec_sha256,
                    approved_plan_sha256: &decision.approved_plan_sha256,
                },
            )
        };
        assert!(matches(&decision));

        let mut changed = decision.clone();
        changed.created_revision += 1;
        assert!(!matches(&changed));
        let mut changed = decision.clone();
        changed.created_at_unix_ms += 1;
        assert!(!matches(&changed));
        let mut changed = decision.clone();
        changed.source_message_id.push_str("-changed");
        assert!(!matches(&changed));
        let mut changed = decision.clone();
        changed.source_context_sha256 = "9".repeat(64);
        assert!(!matches(&changed));
        let mut changed = decision.clone();
        changed.authorization_receipt.subject_sha256 = "8".repeat(64);
        assert!(!matches(&changed));
    }
}
