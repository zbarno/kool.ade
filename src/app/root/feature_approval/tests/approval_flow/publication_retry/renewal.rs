use super::*;
#[path = "renewal/repository.rs"]
mod repository;
/// Production boundary: consent renewal reads the refreshed immutable Git pin,
/// proves ancestry and unchanged feature content, then atomically replaces only
/// the private pending record. A unit test of navigation merging cannot prove
/// the app's approval receipts and Git object boundary together. Uses synthetic
/// local Git data only; setup cost is one temporary repository.
#[test]
fn stale_publication_consent_renews_only_navigation_delta_for_refreshed_pin() {
    let _shield = crate::core::gitops::test_support::shield("feature-publication-renewal");
    let (mut app, root, _) = setup();
    let initial_pin = repository::initialize_origin(&mut app, &root);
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
    let old_pin = project.state.published_spec_pin.clone().unwrap();
    let feature_markdown = project
        .state
        .active_features
        .iter()
        .find(|(id, _)| id == feature)
        .unwrap()
        .1
        .clone();
    let feature_navigation = root.join("docs/koolade/features/AGENTS.md");
    let original_feature_navigation = std::fs::read_to_string(&feature_navigation).unwrap();
    std::fs::write(
        &feature_navigation,
        format!(
            "{}\n- [existing](./existing.md) - Preserve this unrelated entry.\n",
            original_feature_navigation.trim_end()
        ),
    )
    .unwrap();
    let root_navigation = root.join("docs/koolade/AGENTS.md");
    let original_root_navigation = std::fs::read_to_string(&root_navigation).unwrap();
    std::fs::write(
        &root_navigation,
        format!(
            "{}\n- [other](./other/AGENTS.md) - Preserve this unrelated entry.\n",
            original_root_navigation.trim_end()
        ),
    )
    .unwrap();
    std::fs::write(
        root.join("unrelated.txt"),
        "synthetic unrelated baseline advance\n",
    )
    .unwrap();
    for args in [
        vec![
            "add",
            "unrelated.txt",
            "docs/koolade/features/AGENTS.md",
            "docs/koolade/AGENTS.md",
        ],
        vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.test",
            "commit",
            "-m",
            "Advance synthetic publication baseline",
        ],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(args)
                .current_dir(&root)
                .status()
                .unwrap()
                .success()
        );
    }
    repository::push_and_fetch(&root);
    let expected_identity = crate::domain::ArtifactIdentity::from_markdown(&feature_markdown)
        .unwrap()
        .unwrap();
    project
        .state
        .refresh_published_spec_with_reconciliation()
        .unwrap();
    let Screen::Connected(project) = &mut app.screen else {
        panic!()
    };
    let refreshed_feature = project
        .state
        .active_features
        .iter()
        .find(|(id, _)| id == feature)
        .unwrap();
    assert_eq!(refreshed_feature.1, feature_markdown);
    assert_eq!(
        crate::domain::ArtifactIdentity::from_markdown(&refreshed_feature.1)
            .unwrap()
            .unwrap(),
        expected_identity
    );
    assert!(
        project
            .state
            .workflow
            .approved_features
            .contains_key(feature)
    );
    let new_pin = project.state.published_spec_pin.clone().unwrap();
    assert_ne!(old_pin.commit_sha, new_pin.commit_sha);
    assert_eq!(old_pin.reference, initial_pin.reference);
    assert_eq!(old_pin.repository_id, initial_pin.repository_id);
    assert_eq!(new_pin.reference, old_pin.reference);
    assert_eq!(new_pin.repository_id, old_pin.repository_id);
    let authorization =
        crate::app::root::feature_approval::publication::renewal_preview(project, feature).unwrap();
    let identity = crate::domain::ArtifactIdentity::from_markdown(&feature_markdown)
        .unwrap()
        .unwrap();
    assert_eq!(authorization.baseline, new_pin);
    assert_eq!(authorization.feature_id, feature);
    assert_eq!(authorization.feature_uid, identity.uid);
    assert_eq!(
        authorization.proposed_changes[0].path,
        format!("docs/koolade/features/{}.md", identity.uid)
    );
    assert_eq!(authorization.proposed_changes[0].content, feature_markdown);
    assert_eq!(
        authorization.proposed_changes[1].path,
        "docs/koolade/features/AGENTS.md"
    );
    assert_eq!(
        authorization.proposed_changes[2].path,
        "docs/koolade/AGENTS.md"
    );
    assert_eq!(
        crate::core::spec_publication::PublicationConsent::confirmed(
            &authorization.proposed_changes
        )
        .unwrap()
        .digest(),
        authorization.proposed_digest
    );
    let (_, pending_path) = crate::app::root::feature_approval::publication::paths(
        &identity.uid,
        &crate::core::lifecycle::plan_snapshot::from_feature_with_author(
            &project.state.planning_store,
            feature,
            &identity,
            &feature_markdown,
            &crate::core::workflow::feature_contract(&feature_markdown),
        )
        .unwrap()
        .content_hash,
    );
    let pending_before = project.state.planning_store.read(&pending_path).unwrap();
    let mut tampered_authorization = authorization.clone();
    tampered_authorization.proposed_changes[1]
        .content
        .push_str("\n- [tampered](./tampered.md) - Not consented.\n");
    assert!(
        crate::app::root::feature_approval::publication::renew_consent(
            project,
            &tampered_authorization
        )
        .is_err()
    );
    assert_eq!(
        project.state.planning_store.read(&pending_path).unwrap(),
        pending_before
    );
    let prior_consent: serde_json::Value = serde_json::from_slice(&pending_before).unwrap();
    let mut branch_digest = sha2::Sha256::new();
    use sha2::Digest;
    branch_digest.update(old_pin.commit_sha.as_bytes());
    branch_digest.update(prior_consent["consent_sha256"].as_str().unwrap().as_bytes());
    let branch_id = format!("{:x}", branch_digest.finalize());
    let prior_branch = format!("docs/koolade-spec-{}", &branch_id[..16]);
    assert!(
        std::process::Command::new("git")
            .args(["push", "origin", &format!("main:refs/heads/{prior_branch}")])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        crate::core::spec_publication::ensure_no_prior_publication_branch(
            &root,
            &old_pin,
            prior_consent["consent_sha256"].as_str().unwrap(),
        )
        .is_err()
    );
    assert!(
        crate::app::root::feature_approval::publication::renew_consent(project, &authorization)
            .is_err()
    );
    assert_eq!(
        project.state.planning_store.read(&pending_path).unwrap(),
        pending_before
    );
    assert!(
        std::process::Command::new("git")
            .args(["push", "origin", &format!(":refs/heads/{prior_branch}")])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    let mut stale_authorization = authorization.clone();
    stale_authorization.baseline = old_pin;
    assert!(
        crate::app::root::feature_approval::publication::renew_consent(
            project,
            &stale_authorization
        )
        .is_err()
    );
    assert_eq!(
        project.state.planning_store.read(&pending_path).unwrap(),
        pending_before
    );
    crate::app::root::feature_approval::publication::renew_consent(project, &authorization)
        .unwrap();
    let markdown = project
        .state
        .active_features
        .iter()
        .find(|(id, _)| id == feature)
        .unwrap()
        .1
        .clone();
    let identity = crate::domain::ArtifactIdentity::from_markdown(&markdown)
        .unwrap()
        .unwrap();
    let snapshot = crate::core::lifecycle::plan_snapshot::from_feature_with_author(
        &project.state.planning_store,
        feature,
        &identity,
        &markdown,
        &crate::core::workflow::feature_contract(&markdown),
    )
    .unwrap();
    let (_, pending_path) = crate::app::root::feature_approval::publication::paths(
        &identity.uid,
        &snapshot.content_hash,
    );
    let renewed: serde_json::Value =
        serde_json::from_slice(&project.state.planning_store.read(&pending_path).unwrap()).unwrap();
    assert_eq!(renewed["published_pin"]["commit_sha"], new_pin.commit_sha);
    assert_eq!(renewed["changes"][0]["content"], feature_markdown);
    assert!(
        renewed["changes"][1]["content"]
            .as_str()
            .unwrap()
            .contains("Preserve this unrelated entry.")
    );
    assert!(
        renewed["changes"][2]["content"]
            .as_str()
            .unwrap()
            .contains("Preserve this unrelated entry.")
    );
    assert!(
        renewed["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| change["path"] == "docs/koolade/features/AGENTS.md")
    );
    assert!(
        renewed["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| change["path"] == "docs/koolade/AGENTS.md")
    );
    let planning_root = project.state.planning_store.root.clone();
    let receipt_path = crate::app::root::feature_approval::publication::paths(
        &identity.uid,
        &snapshot.content_hash,
    )
    .0;
    crate::app::root::feature_approval::publication::publish_with_test_injection(
        project,
        feature,
        &identity.uid,
        &snapshot.content_hash,
        &markdown,
        |_, _, pin, _changes, consent| {
            crate::app::root::feature_approval::publication::assert_publication_lock_held_in_another_process(
                &planning_root,
                &identity.uid,
            );
            Ok(crate::core::spec_publication::PullRequest {
                url: "https://github.com/fixture-owner/fixture-repo/pull/42".into(),
                target_repository: "fixture-owner/fixture-repo".into(),
                branch: super::publication_branch(&pin.commit_sha, consent.digest()),
                base_commit: pin.commit_sha.clone(),
                head_commit: "d".repeat(40),
            })
        },
    )
    .unwrap();
    assert!(project.state.planning_store.read(receipt_path).is_ok());
    assert!(project.state.planning_store.read(pending_path).is_err());
    drop(app);
    remove_fixture_root(&root);
}
