use super::*;

type WrongScopeCase<'a> = (&'a str, &'a [(&'a str, &'a str)]);

/// Production boundary: a reviewed publication receipt and exact Git tree
/// bytes permit refresh after a squash commit, while a later byte change fails
/// closed. The app fixture supplies real confirmation/review receipts; Git and
/// private storage are temporary local fixtures with no external services.
#[test]
fn exact_consented_squash_publication_unblocks_refresh_but_changed_bytes_do_not() {
    let _shield = crate::core::gitops::test_support::shield("feature-publication-refresh");
    let (mut app, root, _) = setup();
    {
        let Screen::Connected(project) = &mut app.screen else {
            panic!()
        };
        // This synthetic origin is read only for trusted target resolution;
        // the fixture performs no network operation.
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
        git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        project
            .state
            .refresh_published_spec_with_reconciliation()
            .unwrap();
    }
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
    let mut published_changes = Vec::new();
    crate::app::root::feature_approval::publication::publish_with_test_injection(
        project,
        feature,
        &identity.uid,
        &snapshot.content_hash,
        &markdown,
        |_, _, pin, changes, consent| {
            published_changes = changes.to_vec();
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
    assert!(!published_changes.is_empty());
    assert_eq!(
        base.commit_sha,
        project
            .state
            .published_spec_pin
            .as_ref()
            .unwrap()
            .commit_sha
    );

    // A single squash-style commit contains the reviewed documents, while the
    // PR head recorded in the receipt is deliberately not its ancestor.
    for change in &published_changes {
        let path = root.join(&change.path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, change.content.as_bytes()).unwrap();
    }
    let mut add = std::process::Command::new("git");
    add.arg("-C").arg(&root).args(["add", "--"]);
    for change in &published_changes {
        add.arg(&change.path);
    }
    assert!(add.status().unwrap().success());
    assert!(
        std::process::Command::new("git")
            .arg("-C")
            .arg(&root)
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.test",
                "commit",
                "-qm",
                "Squash reviewed feature publication",
            ])
            .status()
            .unwrap()
            .success()
    );
    git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let receipt_path = crate::app::root::feature_approval::publication::paths(
        &identity.uid,
        &snapshot.content_hash,
    )
    .0;
    let receipt_bytes = project.state.planning_store.read(&receipt_path).unwrap();
    git(
        &root,
        &[
            "remote",
            "set-url",
            "origin",
            "https://github.com/changed-owner/changed-repository.git",
        ],
    );
    assert!(
        project
            .state
            .refresh_published_spec_with_reconciliation()
            .is_err(),
        "a changed trusted origin must not authorize refresh"
    );
    git(
        &root,
        &[
            "remote",
            "set-url",
            "origin",
            "https://github.com/fixture-owner/fixture-repo.git",
        ],
    );
    git(
        &root,
        &["remote", "set-url", "origin", "unsupported-origin.git"],
    );
    assert!(
        crate::core::spec_publication::trusted_github_repository(&root).is_err(),
        "an unsupported trusted origin must fail closed"
    );
    assert!(
        project
            .state
            .refresh_published_spec_with_reconciliation()
            .is_err()
    );
    git(
        &root,
        &[
            "remote",
            "set-url",
            "origin",
            "https://github.com/fixture-owner/fixture-repo.git",
        ],
    );
    let wrong_scope_cases: [WrongScopeCase<'_>; 4] = [
        (
            "repository ID",
            &[("repository_id", "primary-code:wrong-repository")],
        ),
        ("published ref", &[("published_ref", "refs/heads/release")]),
        (
            "PR URL",
            &[(
                "pull_request_url",
                "https://github.com/wrong-owner/wrong-repo/pull/41",
            )],
        ),
        (
            "joint target and URL tampering",
            &[
                ("target_repository", "attacker/other-repository"),
                (
                    "pull_request_url",
                    "https://github.com/attacker/other-repository/pull/41",
                ),
            ],
        ),
    ];
    for (scope, edits) in wrong_scope_cases {
        let mut tampered: serde_json::Value = serde_json::from_slice(&receipt_bytes).unwrap();
        for &(field, wrong_value) in edits {
            tampered[field] = wrong_value.into();
        }
        project
            .state
            .planning_store
            .atomic_write(&receipt_path, &serde_json::to_vec(&tampered).unwrap())
            .unwrap();
        assert!(
            project
                .state
                .refresh_published_spec_with_reconciliation()
                .is_err(),
            "wrong receipt {scope} must not authorize refresh"
        );
        project
            .state
            .planning_store
            .atomic_write(&receipt_path, &receipt_bytes)
            .unwrap();
    }
    project
        .state
        .refresh_published_spec_with_reconciliation()
        .unwrap();
    assert!(
        crate::app::root::feature_approval::publication::generation_blocker(project, feature)
            .is_none()
    );

    let feature_path = root.join(crate::core::published_specs::feature_document_path(
        &identity.uid,
    ));
    std::fs::write(
        &feature_path,
        format!("{markdown}\nUnconsented byte change.\n"),
    )
    .unwrap();
    git(&root, &["add", "--", feature_path.to_str().unwrap()]);
    git(
        &root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.test",
            "commit",
            "-qm",
            "Change published feature after consent",
        ],
    );
    git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    assert!(
        project
            .state
            .refresh_published_spec_with_reconciliation()
            .is_err()
    );
    drop(app);
    remove_fixture_root(&root);
}

fn git(root: &std::path::Path, args: &[&str]) {
    assert!(
        std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .status()
            .unwrap()
            .success(),
        "synthetic Git command failed: git {args:?}"
    );
}
