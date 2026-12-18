use super::{CorrectivePlanItemV1, FailedChecklistRemediationV1, valid_ids};
use crate::core::lifecycle::types::{is_git_oid, is_sha256, is_uuid};

impl FailedChecklistRemediationV1 {
    pub(super) fn well_formed(&self) -> bool {
        self.prior_plan.failed_checklist.is_none()
            && self.prior_plan.well_formed()
            && is_uuid(&self.prior_decision_uid)
            && self.prior_decision_uid == self.prior_plan.decision_uid
            && is_uuid(&self.rejected_receipt_uid)
            && self.rejected_receipt_uid != self.prior_plan.rejected_receipt_uid
            && is_git_oid(&self.rejected_head_sha)
            && is_sha256(&self.rejected_diff_sha256)
            && is_sha256(&self.rejected_subject_sha256)
            && self.rejected_head_sha != self.prior_plan.rejected_head_sha
            && self.rejected_diff_sha256 != self.prior_plan.rejected_diff_sha256
            && self.rejected_subject_sha256 != self.prior_plan.rejected_subject_sha256
            && valid_ids(&self.blocking_finding_ids, 128)
            && is_sha256(&self.review_receipt_sha256)
            && is_uuid(&self.revised_decision_uid)
            && self.revised_direction_text.len() <= 8_000
            && !self.revised_direction_text.contains('\0')
            && revised_direction_is_valid(self)
            && self.prior_item_uids
                == self
                    .prior_plan
                    .items
                    .iter()
                    .map(|item| item.item_uid.clone())
                    .collect::<Vec<_>>()
            && !self.failed_item_indexes.is_empty()
            && self.failed_item_indexes.len() <= self.prior_plan.items.len()
            && self
                .failed_item_indexes
                .iter()
                .enumerate()
                .all(|(index, item)| {
                    (*item as usize) < self.prior_plan.items.len()
                        && (index == 0 || self.failed_item_indexes[index - 1] < *item)
                })
            && !self.bindings.is_empty()
            && self.bindings.len() <= 128
            && self.bindings.iter().all(|binding| {
                !binding.finding_id.trim().is_empty()
                    && binding.finding_id.len() <= 128
                    && !binding.finding_id.contains('\0')
                    && (binding.prior_item_index as usize) < self.prior_plan.items.len()
                    && self.prior_plan.items[binding.prior_item_index as usize].item_uid
                        == binding.prior_item_uid
            })
            && self.bindings.iter().enumerate().all(|(index, binding)| {
                index == 0 || pair_key(&self.bindings[index - 1]) < pair_key(binding)
            })
            && self.failed_item_indexes.iter().all(|item_index| {
                self.bindings
                    .iter()
                    .any(|binding| binding.prior_item_index == *item_index)
            })
            && self.bindings.iter().all(|binding| {
                self.failed_item_indexes.contains(&binding.prior_item_index)
                    && self.blocking_finding_ids.contains(&binding.finding_id)
            })
            && self.blocking_finding_ids.iter().all(|finding_id| {
                self.bindings
                    .iter()
                    .any(|binding| &binding.finding_id == finding_id)
            })
    }
}

pub(super) fn revised_items_match(
    failed: &FailedChecklistRemediationV1,
    revised_items: &[CorrectivePlanItemV1],
) -> bool {
    let Ok(items) = CorrectivePlanItemV1::parse_direction(
        &failed.revised_decision_uid,
        &failed.revised_direction_text,
    ) else {
        return false;
    };
    if items.len() != failed.prior_plan.items.len() || items != revised_items {
        return false;
    }
    let mut test_names = std::collections::HashSet::new();
    for (index, (prior, revised)) in failed.prior_plan.items.iter().zip(items.iter()).enumerate() {
        if !failed.failed_item_indexes.contains(&(index as u8)) {
            if revised.instruction != prior.instruction {
                return false;
            }
            continue;
        }
        let Some(appended) = revised.instruction.strip_prefix(&prior.instruction) else {
            return false;
        };
        if !appended.chars().next().is_some_and(char::is_whitespace) {
            return false;
        }
        let fields = revised
            .instruction
            .split_ascii_whitespace()
            .filter_map(|token| token.split_once('='))
            .collect::<Vec<_>>();
        let source_paths = fields
            .iter()
            .filter(|(key, _)| *key == "require-source-change")
            .map(|(_, value)| *value)
            .collect::<Vec<_>>();
        let test_obligations = fields
            .iter()
            .filter(|(key, _)| *key == "require-new-rust-test")
            .map(|(_, value)| *value)
            .collect::<Vec<_>>();
        if source_paths.len() != 1
            || test_obligations.len() != 1
            || !safe_source_path(source_paths[0])
            || !rust_test_name(test_obligations[0])
            || !test_names.insert(test_obligations[0])
        {
            return false;
        }
    }
    true
}

fn revised_direction_is_valid(failed: &FailedChecklistRemediationV1) -> bool {
    let Ok(items) = CorrectivePlanItemV1::parse_direction(
        &failed.revised_decision_uid,
        &failed.revised_direction_text,
    ) else {
        return false;
    };
    revised_items_match(failed, &items)
}

fn pair_key(binding: &super::FailedChecklistFindingBindingV1) -> (u8, &str) {
    (binding.prior_item_index, binding.finding_id.as_str())
}

fn safe_source_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 1024
        && !path.starts_with('/')
        && !path.contains('\\')
        && path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b'/'))
        && path
            .split('/')
            .all(|component| !component.is_empty() && component != "." && component != "..")
        && path
            .rsplit('/')
            .next()
            .is_some_and(|filename| filename.ends_with(".rs"))
}

fn rust_test_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && name.as_bytes()[0].is_ascii_alphabetic()
}
