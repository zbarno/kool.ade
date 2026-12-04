use super::{EvidenceConfidentiality, EvidenceItem, EvidenceOrigin};
use crate::domain::chatlog::{ChatMessage, ChatRole};
use std::collections::BTreeSet;

/// Resolve just the answers the current assessment cites. Preserve their
/// provenance as user reports when the independent reviewer examines them.
pub(super) fn cited<'a>(
    references: &[String],
    messages: impl Iterator<Item = &'a ChatMessage>,
    revision: &str,
    workspace: &str,
) -> Result<Vec<EvidenceItem>, String> {
    let mut requested: BTreeSet<_> = references
        .iter()
        .filter_map(|reference| reference.strip_prefix("plan-review-answer:"))
        .collect();
    if requested.is_empty() {
        return Ok(Vec::new());
    }
    let mut evidence = Vec::new();
    for answer in messages {
        if answer.role == ChatRole::User
            && !answer.clarification
            && answer.answer_context.as_deref() == Some(revision)
            && requested.remove(answer.id.as_str())
        {
            evidence.push(EvidenceItem {
                id: format!("plan-review-answer:{}", answer.id),
                workspace_uid: workspace.to_owned(),
                origin: EvidenceOrigin::User,
                confidentiality: EvidenceConfidentiality::WorkspacePrivate,
                source: "User-reported evidence on the assessed plan card".into(),
                content: crate::core::context_build::clip_bytes(&answer.text, 4096),
            });
        }
    }
    if !requested.is_empty() {
        return Err("A plan-card answer cited by the assessment is unavailable for the confirmed revision. Reassess the plan before retrying review.".into());
    }
    Ok(evidence)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reviewer_receives_only_cited_user_answers_bound_to_the_confirmed_revision() {
        let message = |role, text, revision: &str| {
            let mut message = ChatMessage::new(role, text, None);
            message.answer_context = Some(revision.to_owned());
            message
        };
        let factual = message(
            ChatRole::User,
            "The caller passes a list of strings.",
            "current",
        );
        let other = message(ChatRole::User, "Uncited private note", "current");
        let references = vec![
            format!("plan-review-answer:{}", factual.id),
            "feature:sample".into(),
        ];
        let evidence = cited(
            &references,
            [&other, &factual].into_iter(),
            "current",
            "workspace",
        )
        .unwrap();
        assert_eq!(evidence.len(), 1);
        assert_eq!(evidence[0].content, factual.text);
        assert_eq!(evidence[0].id, references[0]);
        assert_eq!(evidence[0].origin, EvidenceOrigin::User);
        assert!(cited(&references, [&factual].into_iter(), "another", "workspace").is_err());
        let mut clarification = factual.clone();
        clarification.clarification = true;
        assert!(
            cited(
                &references,
                [&clarification].into_iter(),
                "current",
                "workspace"
            )
            .is_err()
        );
        let mut agent = factual;
        agent.role = ChatRole::Agent;
        assert!(cited(&references, [&agent].into_iter(), "current", "workspace").is_err());
    }
}
