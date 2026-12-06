use super::*;
use crate::artifacts::planning_store::StoreMode;

#[test]
fn includes_only_the_current_features_matching_accepted_decision() {
    let root = tempfile::tempdir().unwrap();
    let uid = uuid::Uuid::new_v4().to_string();
    let store = PlanningStore::new(uuid::Uuid::new_v4(), root.path(), StoreMode::ManagedLocal);
    let path = "planning/decisions/ADR-001-adopt-alt-a-for-f1.md";
    let markdown = format!(
        "# ADR-001: Adopt Alt A for F1\n<!-- koolade-artifact-id:v1 {{\"uid\":\"{}\",\"displayId\":\"ADR-001\",\"title\":\"Adopt Alt A for F1\",\"parentUid\":\"{uid}\"}} -->\n\nStatus: Accepted\n\n## Decision\n\n**Alt A: Use the collection length.**\n\n## Alternatives considered\n\nTraversal.\n",
        uuid::Uuid::new_v4()
    );
    store.atomic_create(path, markdown.as_bytes()).unwrap();
    let feature =
        format!("## Selected Plan\n\n**Alternative:** A\n\n**Decision record:** `{path}`\n");
    let evidence_for = |feature: &str, feature_uid: &str, alternative: &str| {
        evidence(
            &store,
            "F1",
            feature_uid,
            feature,
            alternative,
            "Use the collection length.",
            "fixture",
        )
    };
    let adopted = evidence_for(&feature, &uid, "A").unwrap();
    assert!(adopted.content.contains("Use the collection length."));
    assert!(!adopted.content.contains("Traversal."));
    assert!(evidence_for(&feature, &uid, "B").is_none());
    assert!(evidence_for(&feature, &uuid::Uuid::new_v4().to_string(), "A").is_none());
    assert!(evidence_for(&feature.replace("planning/decisions", "state"), &uid, "A").is_none());
}

#[test]
fn generated_plan_uses_only_an_unambiguous_accepted_choice_for_the_same_feature() {
    let root = tempfile::tempdir().unwrap();
    let feature_uid = uuid::Uuid::new_v4().to_string();
    let other_feature = uuid::Uuid::new_v4().to_string();
    let store = PlanningStore::new(uuid::Uuid::new_v4(), root.path(), StoreMode::ManagedLocal);
    let save = |number, parent_uid: &str, objective: &str| {
        let id = format!("ADR-{number:03}");
        let markdown = format!(
            "# {id}: Adopt Alt A for F1\n<!-- koolade-artifact-id:v1 {{\"uid\":\"{}\",\"displayId\":\"{id}\",\"title\":\"Adopt Alt A for F1\",\"parentUid\":\"{parent_uid}\"}} -->\n\nStatus: Accepted\n\n## Decision\n\n**Alt A: {objective}**\n\n## Alternatives considered\n\nOther approach.\n",
            uuid::Uuid::new_v4()
        );
        store
            .atomic_create(
                format!("planning/decisions/{id}-adopt-alt-a-for-f1.md"),
                markdown.as_bytes(),
            )
            .unwrap();
    };
    let read = || {
        evidence(
            &store,
            "F1",
            &feature_uid,
            "## Architecture\n\nThe plan uses the collection length.",
            "A",
            "Use the collection length.",
            "fixture",
        )
    };
    save(1, &other_feature, "Use the collection length.");
    save(2, &feature_uid, "Use the old selection.");
    assert!(read().is_none());
    save(3, &feature_uid, "Use the collection length.");
    assert!(read().unwrap().source.contains("ADR-003"));
    save(4, &feature_uid, "Use the collection length.");
    assert!(
        read().is_none(),
        "ambiguous accepted choices must stay unresolved"
    );
}
