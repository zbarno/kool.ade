use super::*;
use sha2::{Digest, Sha256};

#[test]
fn ready_card_requires_the_exact_pinned_document_to_claim_publication() {
    let uid = feature_uid();
    let draft = draft_body(&uid);
    let identity = crate::domain::ArtifactIdentity::from_markdown(&draft)
        .unwrap()
        .unwrap();
    let body = crate::domain::ChangeMetadata::write_markdown(
        &draft,
        &identity,
        crate::domain::ChangeStatus::Ready,
    )
    .unwrap();
    let fx = fixture();
    let mut state = with_feature(&fx, &identity.display_id, &body);
    let path = crate::core::published_specs::feature_document_path(&uid);
    let mut work = vec![intent_root(&uid)];
    for (pinned_body, expected) in [
        (None, false),
        (Some(body.as_str()), true),
        (Some("older"), false),
    ] {
        if let Some(markdown) = pinned_body {
            state.published_feature_hashes.insert(
                path.clone(),
                format!("{:x}", Sha256::digest(markdown.as_bytes())),
            );
        }
        run(&state, &mut work).unwrap();
        let card = work
            .iter()
            .find_map(|work| work.plan_confirmation.as_ref())
            .unwrap();
        assert_eq!(card.pin_is_published, expected);
    }
}
