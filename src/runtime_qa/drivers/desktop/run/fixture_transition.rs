use std::{path::Path, process::Command};

use crate::runtime_qa::{QaRunRequestV1, desktop_git_fixture::PRIVATE_CHECKOUT};

pub(super) fn advance(request: &QaRunRequestV1, from: &str, to: &str) -> Result<String, String> {
    let bundle = request
        .desktop_git_bundle_path()?
        .ok_or("QA request has no Git fixture")?;
    advance_in(
        Path::new(PRIVATE_CHECKOUT),
        &Path::new("/workspace").join(bundle),
        from,
        to,
    )
}

fn advance_in(checkout: &Path, bundle: &Path, from: &str, to: &str) -> Result<String, String> {
    let git_dir = checkout.join(".git");
    if std::fs::canonicalize(&git_dir).ok().as_deref() != Some(git_dir.as_path())
        || !git_dir.is_dir()
        || git_dir.join("commondir").exists()
    {
        return Err("Fixture transition requires the staged standalone checkout".into());
    }
    let git = || {
        let mut command = Command::new("/usr/bin/git");
        command
            .env_clear()
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .current_dir(checkout)
            .arg("--git-dir")
            .arg(&git_dir)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "protocol.allow=never",
            ]);
        command
    };
    let heads = git()
        .args(["bundle", "list-heads"])
        .arg(bundle)
        .output()
        .map_err(|_| "Could not inspect approved fixture branches")?;
    let advertised = String::from_utf8(heads.stdout).map_err(|_| "Invalid fixture branch list")?;
    let contains = |oid: &str| {
        advertised.lines().any(|line| {
            line.split_once(' ')
                .is_some_and(|(hash, name)| hash == oid && name.starts_with("refs/heads/"))
        })
    };
    if !heads.status.success() || !contains(from) || !contains(to) || from == to {
        return Err("Fixture transition must reference two distinct approved branch tips".into());
    }
    let changed = git()
        .args([
            "update-ref",
            "--no-deref",
            "refs/remotes/origin/main",
            to,
            from,
        ])
        .output()
        .map_err(|_| "Could not update the fixture base")?;
    if !changed.status.success() {
        return Err("Could not advance the fixture from the expected base".into());
    }
    Ok(format!("Fixture origin/main changed from {from} to {to}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exercise the driver's Git operations on real refs. A string validator
    // cannot show that a stale transition is refused or that HEAD stays put.
    // Uses local Git, two empty commits and a small bundle; no network or daemon.
    #[test]
    fn only_the_expected_published_fixture_ref_moves() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path();
        let git = |args: &[&str]| {
            let result = Command::new("/usr/bin/git")
                .current_dir(repo)
                .env_clear()
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .args([
                    "-c",
                    "user.name=Fixture",
                    "-c",
                    "user.email=qa@example.invalid",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            String::from_utf8(result.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "--allow-empty", "-qm", "initial"]);
        let initial = git(&["rev-parse", "HEAD"]);
        git(&["switch", "-qc", "changed"]);
        git(&["commit", "--allow-empty", "-qm", "changed"]);
        let changed = git(&["rev-parse", "HEAD"]);
        git(&["switch", "-q", "main"]);
        git(&["bundle", "create", "fixture.bundle", "--branches"]);
        git(&["update-ref", "refs/remotes/origin/main", &initial]);
        let bundle = repo.join("fixture.bundle");
        assert!(advance_in(repo, &bundle, &initial, &"a".repeat(40)).is_err());
        advance_in(repo, &bundle, &initial, &changed).unwrap();
        assert!(advance_in(repo, &bundle, &initial, &changed).is_err());
        assert_eq!(git(&["rev-parse", "refs/remotes/origin/main"]), changed);
        assert_eq!(git(&["rev-parse", "HEAD"]), initial);
        advance_in(repo, &bundle, &changed, &initial).unwrap();
        assert_eq!(git(&["rev-parse", "refs/remotes/origin/main"]), initial);
    }
}
