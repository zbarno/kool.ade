use super::*;

/// Production boundary: a real v3 legacy receipt is reconsented through the
/// app, then proved by refresh against a squash commit. Unit tests cannot join
/// approval receipts, private consent storage, Git ancestry, and refresh
/// reconciliation. Uses one synthetic local Git repository and no services.
#[test]
fn legacy_receipt_reconsent_proves_squash_refresh_and_fails_closed() {
    let _shield = crate::core::gitops::test_support::shield("feature-supplemental-refresh");
    let (mut app, root, _) = setup();
    git(
        &root,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/fixture-owner/fixture-repo.git",
        ],
    );
    git(
        &root,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    // Keep the fixture's UUID-named CHG-004 document, but remove its link from
    // this baseline so publication can add the approved feature link.
    std::fs::write(
        root.join("docs/koolade/features/task-intents.md"),
        "# Task intents\n\nSynthetic guide for publication navigation tests.\n",
    )
    .unwrap();
    std::fs::write(
        root.join("docs/koolade/features/AGENTS.md"),
        "# Navigation\n\n- [task-intents.md](./task-intents.md) - Synthetic task intent guide.\n",
    )
    .unwrap();
    git(&root, &["add", "docs/koolade/features"]);
    git(
        &root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.test",
            "commit",
            "-qm",
            "Prepare unpublished feature fixture",
        ],
    );
    git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let Screen::Connected(project) = &mut app.screen else {
        panic!()
    };
    project
        .state
        .refresh_published_spec_with_reconciliation()
        .unwrap();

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
    let snapshot = crate::app::root::feature_approval::publication::reviewed_snapshot(
        project,
        feature,
        &identity.uid,
        &markdown,
    )
    .unwrap();
    let base = project.state.published_spec_pin.clone().unwrap();
    crate::app::root::feature_approval::publication::stage(
        project,
        feature,
        &identity.uid,
        &snapshot.content_hash,
        &markdown,
    )
    .unwrap();
    crate::app::root::feature_approval::publication::publish_with_test_injection(
        project,
        feature,
        &identity.uid,
        &snapshot.content_hash,
        &markdown,
        |_, _, pin, _, consent| {
            Ok(crate::core::spec_publication::PullRequest {
                url: "https://github.com/fixture-owner/fixture-repo/pull/41".into(),
                target_repository: "fixture-owner/fixture-repo".into(),
                branch: super::publication_branch(&pin.commit_sha, consent.digest()),
                base_commit: pin.commit_sha.clone(),
                head_commit: "e".repeat(40),
            })
        },
    )
    .unwrap();

    // Rewrite the genuine receipt as the exact historical append-order v3
    // consent so the production supplemental validator must reconstruct it.
    let (receipt_path, _) = crate::app::root::feature_approval::publication::paths(
        &identity.uid,
        &snapshot.content_hash,
    );
    let receipt_bytes = project.state.planning_store.read(&receipt_path).unwrap();
    let mut receipt: serde_json::Value = serde_json::from_slice(&receipt_bytes).unwrap();
    let reader = crate::core::published_specs::PublishedSpecReader::new(
        &root,
        base.repository_id.clone(),
        base.reference.clone(),
    )
    .unwrap();
    let baseline_index = reader
        .read_optional(&base, "docs/koolade/features/AGENTS.md")
        .unwrap()
        .map_or_else(|| "# Navigation\n".to_owned(), |doc| doc.content);
    let legacy_index =
        crate::core::published_specs::append_legacy_feature_link(&baseline_index, &identity.uid)
            .unwrap();
    let baseline_root = reader
        .read_optional(&base, "docs/koolade/AGENTS.md")
        .unwrap()
        .map_or_else(|| "# Navigation\n".to_owned(), |doc| doc.content);
    let documents = vec![
        crate::core::spec_publication::DocumentationChange {
            path: crate::core::published_specs::feature_document_path(&identity.uid),
            content: markdown.clone(),
        },
        crate::core::spec_publication::DocumentationChange {
            path: "docs/koolade/features/AGENTS.md".into(),
            content: legacy_index,
        },
        crate::core::spec_publication::DocumentationChange {
            path: "docs/koolade/AGENTS.md".into(),
            content: baseline_root,
        },
    ];
    let consent = crate::core::spec_publication::PublicationConsent::confirmed(&documents).unwrap();
    use sha2::Digest;
    let mut branch_hash = sha2::Sha256::new();
    branch_hash.update(base.commit_sha.as_bytes());
    branch_hash.update(consent.digest().as_bytes());
    let branch_id = format!("{:x}", branch_hash.finalize());
    receipt["branch"] = format!("docs/koolade-spec-{}", &branch_id[..16]).into();
    receipt["consent_sha256"] = consent.digest().into();
    receipt["document_paths"] =
        serde_json::to_value(documents.iter().map(|d| d.path.clone()).collect::<Vec<_>>()).unwrap();
    receipt["document_sha256"] = serde_json::to_value(
        documents
            .iter()
            .map(|d| {
                (
                    d.path.clone(),
                    format!("{:x}", sha2::Sha256::digest(d.content.as_bytes())),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>(),
    )
    .unwrap();
    let legacy_receipt = serde_json::to_vec_pretty(&receipt).unwrap();
    project
        .state
        .planning_store
        .atomic_write(&receipt_path, &legacy_receipt)
        .unwrap();

    let authorization =
        crate::app::root::feature_approval::publication::renewal_preview(project, feature).unwrap();
    assert!(authorization.supplemental_receipt_sha256.is_some());
    crate::app::root::feature_approval::publication::renew_consent(project, &authorization)
        .unwrap();
    let supplemental_path = format!(
        "state/feature_publications/supplemental/{}-{}.json",
        identity.uid, snapshot.content_hash
    );
    let supplemental_bytes = project
        .state
        .planning_store
        .read(&supplemental_path)
        .unwrap();
    let mut add = std::process::Command::new("git");
    add.arg("-C").arg(&root).args(["add", "--"]);
    for document in &authorization.proposed_changes {
        let path = root.join(&document.path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &document.content).unwrap();
        add.arg(&document.path);
    }
    assert!(add.status().unwrap().success());
    git(
        &root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.test",
            "commit",
            "-qm",
            "Squash corrected feature publication",
        ],
    );
    let index_after_squash = std::fs::read(root.join("docs/koolade/features/AGENTS.md")).unwrap();
    std::fs::write(root.join("unrelated.txt"), "Unrelated main update.\n").unwrap();
    git(&root, &["add", "unrelated.txt"]);
    git(
        &root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.test",
            "commit",
            "-qm",
            "Advance main with unrelated documentation",
        ],
    );
    assert_eq!(
        std::fs::read(root.join("docs/koolade/features/AGENTS.md")).unwrap(),
        index_after_squash,
        "intervening main commit must leave both published indexes unchanged"
    );
    git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);

    project
        .state
        .planning_store
        .remove(&supplemental_path)
        .unwrap();
    assert!(
        project
            .state
            .refresh_published_spec_with_reconciliation()
            .is_err(),
        "refresh without explicit supplemental consent must fail"
    );
    project
        .state
        .planning_store
        .atomic_write(&supplemental_path, &supplemental_bytes)
        .unwrap();
    let mut tampered: serde_json::Value = serde_json::from_slice(&supplemental_bytes).unwrap();
    tampered["consent_sha256"] = "0".repeat(64).into();
    project
        .state
        .planning_store
        .atomic_write(&supplemental_path, &serde_json::to_vec(&tampered).unwrap())
        .unwrap();
    assert!(
        project
            .state
            .refresh_published_spec_with_reconciliation()
            .is_err(),
        "tampered supplemental consent must fail"
    );
    project
        .state
        .planning_store
        .atomic_write(&supplemental_path, &supplemental_bytes)
        .unwrap();
    project
        .state
        .refresh_published_spec_with_reconciliation()
        .unwrap();
    drop(app);
    remove_fixture_root(&root);
}

fn git(root: &std::path::Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "synthetic Git command failed");
}
