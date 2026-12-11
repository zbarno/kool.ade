use super::super::PassMode;

pub(super) fn question_context(question: &crate::core::planning::QuestionV1) -> String {
    let options = question
        .options
        .iter()
        .map(|option| {
            format!(
                "{}: {} (tradeoffs: {})",
                option.id, option.label, option.tradeoffs
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    format!(
        "{}: category={:?}; domain={}; options=[{}]; question={}; reason={}",
        question.uid,
        question.category,
        question.decision_domain,
        options,
        question.question,
        question.reason
    )
}

pub(super) fn resolution_guidance(
    mode: PassMode,
    has_no_open_questions: bool,
    repository_evidence_id: &str,
) -> String {
    if mode == PassMode::ReadinessAssessment {
        return "This is a readiness assessment of the plan. Do not resolve, answer, or supersede any existing open question. Return an empty resolvedQuestions array and an empty draftChanges array. Preserve existing user decisions; do not infer approval or authorization.".into();
    }
    if has_no_open_questions {
        return "There are no open questions for this revision. Return an empty resolvedQuestions array and assess the requirements on their evidence.".into();
    }
    format!(
        "Use resolvedQuestions only for listed open technical questions whose resolution is supported by supplied repository evidence. A resolution must cite the exact repository evidence ID '{repository_evidence_id}' in evidenceRefs; if that evidence does not support the choice, leave the question open. Never decide a human-selected issue, account, fixture, timing, UX, or scope choice, even when categorized as Operations or Testing. selectedOptionId is optional and, when supplied, must exactly match an option ID listed for that question; never derive an ID from its label."
    )
}

/// Readiness requests already carry every question and answer in typed fields.
/// Repeating their full records as evidence can crowd out the feature contract.
pub(super) fn include_question_evidence(mode: PassMode) -> bool {
    mode != PassMode::ReadinessAssessment
}

pub(super) fn readiness_evidence_guidance(mode: PassMode) -> &'static str {
    if mode == PassMode::ReadinessAssessment {
        "This is a pre-approval assessment: assess whether the plan is complete enough to proceed by requiring supplied source evidence for baseline facts and a planned acceptance-test reference for every current requirement. A planned acceptance test is a verification reference, not a claim that implementation or testing has happened. A baseline feature absent because its implementation is in scope is planned work, not a blocker by itself; missing or contradictory evidence that leaves the baseline genuinely untraced is a blocker. Tests, runtime results, approval records, approved_spec_ref, approved_spec_hash, and live authorization for later implementation or approval stages are not prerequisites and must not be reported as missing-evidence blockers. Keep unresolved user intent, security, privacy, data ownership, authorization, and failure-policy decisions visible as blockers or proposed questions. Distinguish a baseline fact that cannot be verified from a future implementation test that is planned but not yet run."
    } else {
        " Report any missing evidence as a blocker."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readiness_pass_preserves_questions_and_does_not_propose_draft_changes() {
        let guidance = resolution_guidance(
            PassMode::ReadinessAssessment,
            false,
            "assigned-repository:feature",
        );
        assert!(guidance.contains("empty resolvedQuestions array"));
        assert!(guidance.contains("empty draftChanges array"));
        assert!(guidance.contains("Preserve existing user decisions"));
        assert!(guidance.contains("This is a readiness assessment of the plan."));
        assert!(
            guidance.contains(
                "Preserve existing user decisions; do not infer approval or authorization."
            )
        );
        assert!(!include_question_evidence(PassMode::ReadinessAssessment));
    }

    #[test]
    fn technical_resolution_requires_exact_repository_evidence_and_option_ids() {
        let guidance = resolution_guidance(
            PassMode::ClarificationContinuation,
            false,
            "assigned-repository:feature",
        );
        assert!(guidance.contains("assigned-repository:feature"));
        assert!(guidance.contains("option ID listed for that question"));
        assert!(guidance.contains("Never decide a human-selected issue"));
        assert!(include_question_evidence(
            PassMode::ClarificationContinuation
        ));
    }

    #[test]
    fn readiness_evidence_guidance_separates_baseline_trace_from_future_verification() {
        let guidance = readiness_evidence_guidance(PassMode::ReadinessAssessment);
        assert!(guidance.contains("requiring supplied source evidence for baseline facts"));
        assert!(
            guidance.contains("a planned acceptance-test reference for every current requirement")
        );
        assert!(guidance.contains("A planned acceptance test is a verification reference, not a claim that implementation or testing has happened."));
        assert!(guidance.contains("missing or contradictory evidence that leaves the baseline genuinely untraced is a blocker."));
        assert!(guidance.contains("approved_spec_ref, approved_spec_hash, and live authorization for later implementation or approval stages are not prerequisites"));
        assert!(guidance.contains("Keep unresolved user intent, security, privacy, data ownership, authorization, and failure-policy decisions visible as blockers or proposed questions."));
        assert!(guidance.contains("Distinguish a baseline fact that cannot be verified from a future implementation test that is planned but not yet run."));
        assert!(
            !readiness_evidence_guidance(PassMode::ClarificationContinuation)
                .contains("This is a pre-approval assessment:")
        );
        assert!(
            readiness_evidence_guidance(PassMode::ClarificationContinuation)
                .contains("Report any missing evidence as a blocker.")
        );
    }
}
