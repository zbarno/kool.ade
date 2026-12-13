use super::*;

fn publication_branch(base_commit: &str, consent_digest: &str) -> String {
    use sha2::Digest;
    let mut digest = sha2::Sha256::new();
    digest.update(base_commit.as_bytes());
    digest.update(consent_digest.as_bytes());
    let branch_id = format!("{:x}", digest.finalize());
    format!("docs/koolade-spec-{}", &branch_id[..16])
}

/// The publication retry must validate the original consent even after both
/// reviewers approved. A decoder test cannot exercise the private consent,
/// approved snapshot and published pin together. Uses one temporary Git
/// repository and the real validator, with no network or external service.
#[test]
fn generation_retry_reuses_pending_consent_without_starting_tasks() {
    let _shield = crate::core::gitops::test_support::shield("feature-publication-retry");
    let (mut app, root, _) = setup();
    let feature = "CHG-004";
    ensure_test_plan_adopted(&mut app, feature);
    record_test_plan_author(&mut app, feature);
    app.approve_feature_from_board(feature);
    record_test_plan_review(
        &mut app,
        feature,
        crate::core::lifecycle::GateDecision::Approved,
    );
    let Screen::Connected(project) = &mut app.screen else {
        panic!()
    };
    let pending = project
        .state
        .planning_store
        .local_root()
        .join("state/feature_publications/pending");
    let mut entries = std::fs::read_dir(pending).unwrap();
    let candidate = entries.next().unwrap().unwrap().path();
    assert!(entries.next().is_none());
    let mut consent: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&candidate).unwrap()).unwrap();
    consent["consent_sha256"] = "0".repeat(64).into();
    let changed = serde_json::to_vec(&consent).unwrap();
    std::fs::write(&candidate, &changed).unwrap();

    let blocker =
        crate::app::root::feature_approval::publication::generation_blocker(project, feature);
    assert_eq!(
        blocker.as_deref(),
        Some("Blocked: pending consent binding failed")
    );
    assert_eq!(std::fs::read(candidate).unwrap(), changed);
    assert!(project.active_turn.is_none());
    drop(app);
    remove_fixture_root(&root);
}

#[path = "publication_retry/refresh.rs"]
mod refresh;
#[path = "publication_retry/renewal.rs"]
mod renewal;
#[path = "publication_retry/supplemental.rs"]
mod supplemental;
