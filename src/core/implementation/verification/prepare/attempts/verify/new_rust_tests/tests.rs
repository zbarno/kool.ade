use super::*;

#[test]
fn accepts_new_rust_test_declarations_and_rejects_comments_or_plain_functions() {
    assert!(test_source::has_test_function(
        "#[test]\nfn regression_case() { assert_eq!(1, 1); }",
        "regression_case"
    ));
    assert!(test_source::has_test_function(
        "#[tokio::test]\nasync fn async_regression() { assert!(true); }",
        "async_regression"
    ));
    assert!(!test_source::has_test_function(
        "// #[test] fn fake_test() { assert!(false); }",
        "fake_test"
    ));
    assert!(!test_source::has_test_function(
        "#[test]\n// fn fake_test() { assert!(false); }",
        "fake_test"
    ));
    assert!(!test_source::has_test_function(
        "fn ordinary_function() { assert!(true); }",
        "ordinary_function"
    ));
    assert!(!test_source::has_test_function(
        "#[test]\nfn regression_case_extra() { assert!(true); }",
        "regression_case"
    ));
    assert!(!test_source::has_test_function(
        "#[test]\nfn empty_regression() {}\n#[test]\nfn later_test() { assert!(true); }",
        "empty_regression"
    ));
    assert!(!test_source::has_test_function(
        "let _ = \"#[test] fn phantom() { assert!(true); }\";",
        "phantom"
    ));
    assert!(!test_source::has_test_function(
        "macro_rules! fake { () => { #[test] fn macro_body() { assert!(true); } } }",
        "macro_body"
    ));
    assert!(test_source::has_test_function(
        "#[test]\nfn foo() { assert!(true); }\n#[test]\nfn foo_extended() { assert!(true); }",
        "foo"
    ));
    assert!(!test_source::has_test_function(
        "#[test]\n#[ignore]\nfn ignored_test() { assert!(true); }",
        "ignored_test"
    ));
    assert!(!test_source::has_test_function(
        "#[tokio::test(ignore)]\nasync fn ignored_async_test() { assert!(true); }",
        "ignored_async_test"
    ));
}

/// Production boundary: compares a candidate test declaration with Rust blobs
/// in the exact reviewed Git commit. Git-backed fixtures prove novelty across
/// unchanged, moved/reordered, new tracked, and untracked source files; parser
/// unit tests alone cannot prove commit-tree lookup. Setup is a small temporary
/// Git repository; Git is the only external dependency, with no Docker/network.
#[test]
fn git_reviewed_tree_distinguishes_new_tests_from_existing_and_moved_tests() {
    use std::{
        path::Path,
        process::Command,
        sync::{Arc, atomic::AtomicBool, mpsc},
        time::{Duration, Instant},
    };

    fn git(repo: &Path, args: &[&str]) {
        let output = Command::new("git")
            .args(args)
            .current_dir(repo)
            .output()
            .expect("run local Git fixture command");
        assert!(
            output.status.success(),
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn runner() -> Runner {
        let (progress, _updates) = mpsc::channel();
        Runner {
            gh: "gh".into(),
            runtime_config_source: None,
            deadline: Instant::now() + Duration::from_secs(30),
            cancel: Arc::new(AtomicBool::new(false)),
            progress,
            authorization_verifier: None,
        }
    }

    let fixture = tempfile::tempdir().unwrap();
    let repo = fixture.path();
    std::fs::create_dir_all(repo.join("src")).unwrap();
    git(repo, &["init", "-q"]);
    git(repo, &["config", "user.name", "Synthetic Test"]);
    git(
        repo,
        &[
            "config",
            "user.email",
            "synthetic-test@users.noreply.github.com",
        ],
    );
    std::fs::write(
        repo.join("src/original.rs"),
        "#[test]\nfn existing_case() { assert!(true); }\n",
    )
    .unwrap();
    std::fs::write(
        repo.join("src/moved.rs"),
        "#[test]\nfn moved_case() { assert!(true); }\n",
    )
    .unwrap();
    std::fs::write(repo.join("src/matching-not-rust.txt"), "brand_new_case\n").unwrap();
    git(repo, &["add", "src"]);
    git(repo, &["commit", "-q", "-m", "fixture baseline"]);
    let reviewed_head = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(repo)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();

    let runner = runner();
    assert!(
        !contains_new_test(
            repo,
            &runner,
            &reviewed_head,
            "src/original.rs",
            "existing_case"
        )
        .unwrap()
    );
    std::fs::write(
        repo.join("src/original.rs"),
        "#[test]\nfn existing_case() { assert!(true); }\n#[test]\nfn brand_new_case() { assert!(true); }\n",
    )
    .unwrap();
    assert!(
        contains_new_test(
            repo,
            &runner,
            &reviewed_head,
            "src/original.rs",
            "brand_new_case"
        )
        .unwrap()
    );
    std::fs::remove_file(repo.join("src/moved.rs")).unwrap();
    std::fs::write(
        repo.join("src/renamed.rs"),
        "#[test]\nfn candidate() { assert!(true); }\n#[test]\nfn moved_case() { assert!(true); }\n",
    )
    .unwrap();
    assert!(
        !contains_new_test(
            repo,
            &runner,
            &reviewed_head,
            "src/renamed.rs",
            "moved_case"
        )
        .unwrap()
    );
    assert!(
        contains_new_test(repo, &runner, &reviewed_head, "src/renamed.rs", "candidate").unwrap()
    );
    std::fs::write(
        repo.join("src/untracked.rs"),
        "#[test]\nfn untracked_candidate() { assert!(true); }\n",
    )
    .unwrap();
    assert!(
        contains_new_test(
            repo,
            &runner,
            &reviewed_head,
            "src/untracked.rs",
            "untracked_candidate"
        )
        .unwrap()
    );
}

#[test]
fn evidence_rows_are_scoped_to_their_own_checklist_marker() {
    let row = evidence_row(
        "direction_item=decision/1 changed-path=src/one.rs new-test=one_test covers recovery work_id=another",
        "direction_item=decision/1",
    )
    .unwrap();
    assert_eq!(
        row,
        [
            "changed-path=src/one.rs",
            "new-test=one_test",
            "covers",
            "recovery"
        ]
    );
    assert!(
        evidence_row(
            "direction_item=decision/2 changed-path=src/two.rs",
            "direction_item=decision/1"
        )
        .is_none()
    );
    assert!(
        evidence_row(
            "Evidence direction_item=decision/1 changed-path=src/one.rs new-test=one_test substantive",
            "direction_item=decision/1"
        )
        .is_none()
    );
    assert!(
        evidence_row(
            "direction_item=decision/1 changed-path=src/one.rs new-test=one_test work_id=x",
            "direction_item=decision/1"
        )
        .is_none()
    );
    assert!(
        evidence_row(
            "direction_item=decision/1 changed-path=src/one.rs new-test=one_test substantive direction_item=decision/1",
            "direction_item=decision/1"
        )
        .is_none()
    );
}

#[test]
fn only_safe_relative_source_rust_paths_and_function_names_are_accepted() {
    for path in ["src/core.rs", "src/nested/tests.rs"] {
        assert!(safe_rust_path(path));
    }
    for path in [
        "/src/tests.rs",
        "src/../tests.rs",
        "src\\tests.rs",
        "src/tests.txt",
    ] {
        assert!(!safe_rust_path(path));
    }
    assert!(rust_identifier("regression_test_2"));
    assert!(!rust_identifier("two-parts"));
    assert!(!rust_identifier(""));
}
