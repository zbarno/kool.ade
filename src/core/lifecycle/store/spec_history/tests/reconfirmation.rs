use super::*;

#[test]
// Production boundary: explicit feature approval, immutable confirmations and
// lifecycle bridging after a product refresh must agree. Unit record validation
// cannot prove the command preserves the original lifecycle consent. Synthetic
// local Git/PlanningStore fixture only, moderate setup, no external services.
fn reconfirming_the_same_plan_uses_current_product_without_rewriting_lifecycle_consent() {
    let fixture = Fixture::new();
    let mut store = fixture.store();
    let (uid, markdown) = traceability::support::reviewed_feature(
        &fixture,
        &mut store,
        "CHG-983",
        "CHG-983-reconfirmation",
    );
    let (feature, snapshot, old, original_events) = {
        let lifecycle = LifecycleStore::new(&store);
        let feature = lifecycle.load_feature(&uid).unwrap();
        let snapshot = crate::core::lifecycle::plan_snapshot::load_persisted(
            &store,
            feature.plan_snapshot_uid.as_deref().unwrap(),
        )
        .unwrap()
        .unwrap();
        let old =
            crate::core::lifecycle::plan_snapshot::user_confirmation_receipt(&store, &snapshot)
                .unwrap()
                .unwrap();
        let original_events = lifecycle.events_for_feature(&uid).unwrap();
        (feature, snapshot, old, original_events)
    };
    let docs = crate::artifacts::product_docs::load_documents(&store)
        .unwrap()
        .unwrap();
    let doc = &docs[0];
    let path = fixture
        .0
        .join("docs/koolade/product")
        .join(&doc.module.path);
    std::fs::write(&path, format!("{}\nUpdated context.\n", doc.content)).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["add", "docs/koolade/product"])
            .current_dir(&fixture.0)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("git")
            .args(["commit", "-qm", "publish refreshed test product context"])
            .current_dir(&fixture.0)
            .status()
            .unwrap()
            .success()
    );
    let reader =
        crate::core::published_specs::PublishedSpecReader::for_primary_repository(&fixture.0)
            .unwrap();
    store.published_spec_pin = Some(reader.pin().unwrap());
    store.remove("state/spec_drafts/current.json").unwrap();
    let proposal = crate::core::apply::private_document_draft_changes(
        &store,
        &[("feature:CHG-983".into(), markdown.clone())],
    )
    .unwrap();
    store.transaction(&proposal, None).unwrap();
    let lifecycle = LifecycleStore::new(&store);
    let workflow = crate::artifacts::task_docs::load_workflow(&store).unwrap();
    assert!(!crate::core::workflow::feature_approved(
        &store, &workflow, "CHG-983"
    ));
    let trigger = lifecycle
        .enqueue_manual_spec_refresh(&uid, "completed-refresh")
        .unwrap();
    let mut draft = Fixture::draft(&store, feature.revision, trigger.uid);
    draft.decision_refs = feature.decision_refs.clone();
    draft.approved_target_hash = feature.approved_plan_sha256.clone();
    let sequence = lifecycle.load_spec_revision(&uid).unwrap().unwrap().seq;
    lifecycle
        .append_spec_revision(&uid, sequence, draft)
        .unwrap();
    let mut workflow = crate::artifacts::task_docs::load_workflow(&store).unwrap();
    crate::core::workflow::approve_feature(&store, &mut workflow, "CHG-983").unwrap();
    assert!(crate::core::workflow::feature_approved(
        &store, &workflow, "CHG-983"
    ));
    let current =
        crate::core::lifecycle::plan_snapshot::user_confirmation_receipt(&store, &snapshot)
            .unwrap()
            .unwrap();
    assert_ne!(old.receipt_uid, current.receipt_uid);
    let review = crate::core::lifecycle::plan_snapshot::plan_review_receipt(&store, &snapshot)
        .unwrap()
        .unwrap();
    let refreshed = lifecycle
        .reconcile_reviewed_plan(
            &snapshot,
            &markdown,
            feature.readiness_evidence_refs.clone(),
            &current,
            &review,
        )
        .unwrap();
    assert_eq!(refreshed.decision_refs, feature.decision_refs);
    assert_eq!(
        serde_json::to_value(lifecycle.events_for_feature(&uid).unwrap()).unwrap(),
        serde_json::to_value(original_events).unwrap()
    );
    assert_eq!(
        crate::core::lifecycle::plan_snapshot::confirmed_product_spec_hash(&current),
        Some(
            crate::core::lifecycle::product_spec::current_product_hash(&store)
                .unwrap()
                .as_str()
        )
    );
}

// Production boundary: replay into an advanced file-backed lifecycle record
// must preserve its event history and reject receipts for another plan subject.
// Unit validation cannot prove the persisted revision stays unchanged; synthetic
// Git/filesystem fixture only, moderate setup, no external services.
#[test]
fn reviewed_plan_replay_preserves_advanced_lifecycle_and_rejects_changed_subject() {
    let fixture = Fixture::new();
    let mut store = fixture.store();
    let (uid, _) = traceability::support::reviewed_feature(
        &fixture,
        &mut store,
        "CHG-984",
        "CHG-984-advanced-replay",
    );
    let lifecycle = LifecycleStore::new(&store);
    let feature = lifecycle.load_feature(&uid).unwrap();
    let plan = crate::core::lifecycle::plan_snapshot::load_persisted(
        &store,
        feature.plan_snapshot_uid.as_deref().unwrap(),
    )
    .unwrap()
    .unwrap();
    let readiness_refs = feature.readiness_evidence_refs.clone();
    let user = crate::core::lifecycle::plan_snapshot::user_confirmation_receipt(&store, &plan)
        .unwrap()
        .unwrap();
    let review = crate::core::lifecycle::plan_snapshot::plan_review_receipt(&store, &plan)
        .unwrap()
        .unwrap();
    lifecycle
        .apply_feature_event(
            &uid,
            feature.revision,
            &uuid::Uuid::new_v4().to_string(),
            crate::core::lifecycle::FeatureEvent::TaskGraphCreated {
                plan_sha256: plan.content_hash.clone(),
            },
        )
        .unwrap();
    let advanced_revision = store.revision().unwrap();

    let replayed = LifecycleStore::new(&store)
        .reconcile_reviewed_plan(
            &plan,
            "replayed draft",
            readiness_refs.clone(),
            &user,
            &review,
        )
        .unwrap();
    assert_eq!(replayed.phase, FeaturePhase::Executing);
    assert_eq!(store.revision().unwrap(), advanced_revision);

    let mut changed_subject = review;
    changed_subject.subject_sha256 = "0".repeat(64);
    assert!(
        LifecycleStore::new(&store)
            .reconcile_reviewed_plan(
                &plan,
                "replayed draft",
                readiness_refs,
                &user,
                &changed_subject,
            )
            .is_err()
    );
    assert_eq!(store.revision().unwrap(), advanced_revision);
}
