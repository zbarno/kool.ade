use super::*;

mod checklist;
mod report;
#[cfg(test)]
mod tests;

pub(in crate::core::implementation::code_review) use checklist::{
    ValidatedRepairChecklist, consumed_repair_checklist, requirements_with_checklist,
    review_policy_context, validated_repair_checklist,
};
pub(in crate::core::implementation::code_review) use report::{
    from_bound_report, retry_evidence_hash, review_summary,
};

pub(in crate::core::implementation::code_review) fn requirements(
    ticket: &str,
    task_uid: &str,
) -> Vec<String> {
    requirement_matrix(ticket, task_uid)
}
