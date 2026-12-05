use super::*;
use std::{fs, sync::Arc, time::Duration};

/// Exercise the controller lock, final authority check, and Git receive-pack's
/// expected-absent ref lease. A refspec unit test cannot prove the receiver
/// preserves a competing fast-forward. Uses three small local Git repositories.
#[test]
fn create_only_push_preserves_a_branch_created_after_inspection() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source");
    let cache_path = temp.path().join("cache.git");
    let remote = temp.path().join("remote.git");
    let runner = Runner {
        gh: "unavailable".into(),
        runtime_config_source: None,
        deadline: std::time::Instant::now() + Duration::from_secs(30),
        cancel: Arc::default(),
        progress: std::sync::mpsc::channel().0,
        authorization_verifier: None,
    };
    for path in [&source, &remote, &cache_path] {
        fs::create_dir(path)?;
        if path == &source {
            runner.git(path, &["init", "-b", "main"])?;
        } else {
            runner.git(path, &["init", "--bare"])?;
        }
    }
    let commit = |message: &str| -> anyhow::Result<String> {
        runner.git(
            &source,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "--allow-empty",
                "-m",
                message,
            ],
        )?;
        runner.git(&source, &["rev-parse", "HEAD"])
    };
    let before = commit("Original work")?;
    let reviewed = commit("Reviewed work")?;
    let cache = RepositoryCache {
        identity: "a".repeat(64),
        path: cache_path,
        origin_url: Some(remote.to_str().unwrap().to_owned()),
        push_url: None,
        push_identity_url: None,
        fetch_url: None,
    };
    let branch = "refs/heads/koolade/workflow";
    assert!(
        cache
            .push_checked(&source, &reviewed, branch, &runner, true, || anyhow::bail!(
                "operator approval expired"
            ))
            .is_err()
    );
    assert!(
        runner
            .git(&remote, &["show-ref", "--verify", branch])
            .is_err()
    );
    // Another controller creates a compatible ancestor while the original checkout is preparing.
    cache
        .push_checked(&source, &reviewed, branch, &runner, true, || {
            runner.git(
                &source,
                &[
                    "push",
                    remote.to_str().unwrap(),
                    &format!("{before}:{branch}"),
                ],
            )?;
            Ok(())
        })
        .expect_err("an existing branch must survive even if it could fast-forward");
    assert_eq!(runner.git(&remote, &["rev-parse", branch])?, before);
    let assigned = "refs/heads/koolade/new-workflow";
    cache.push_checked(&source, &reviewed, assigned, &runner, true, || Ok(()))?;
    assert_eq!(runner.git(&remote, &["rev-parse", assigned])?, reviewed);
    assert_eq!(runner.git(&remote, &["rev-parse", branch])?, before);
    Ok(())
}
