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
        return "This is a readiness-only assessment. Do not resolve, answer, or supersede any existing open question. Return an empty resolvedQuestions array and an empty draftChanges array. Preserve existing user decisions and report unresolved decisions as readiness blockers or proposed questions.".into();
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
        assert!(guidance.contains("readiness-only assessment"));
        assert!(guidance.contains("empty resolvedQuestions array"));
        assert!(guidance.contains("empty draftChanges array"));
        assert!(guidance.contains("Preserve existing user decisions"));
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
}
