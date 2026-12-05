use super::*;

/// Git must preserve both reviewed histories and leave the checkout intact
/// when a third review conflicts. A reducer cannot prove Git tree semantics.
/// Requires local Git and a short-lived repository with synthetic commits.
#[test]
fn combines_reviewed_heads_reuses_the_result_and_preserves_conflicts() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path();
    let runner = Runner {
        gh: "gh".into(),
        runtime_config_source: None,
        deadline: Instant::now() + Duration::from_secs(30),
        cancel: Arc::new(AtomicBool::new(false)),
        progress: std::sync::mpsc::channel().0,
        authorization_verifier: None,
    };
    let git = |args: &[&str]| runner.git(repo, args).unwrap();
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "Synthetic"]);
    git(&["config", "user.email", "synthetic@example.test"]);
    git(&["commit", "--allow-empty", "-m", "Base"]);
    let base = git(&["rev-parse", "HEAD"]);
    let child = |branch: &str, path: &str, contents: &str| {
        git(&["switch", "-q", "-c", branch, "main"]);
        fs::write(repo.join(path), contents).unwrap();
        git(&["add", path]);
        git(&["commit", "-qm", "Synthetic reviewed child"]);
        let head = git(&["rev-parse", "HEAD"]);
        git(&["switch", "-q", "main"]);
        head
    };
    let first = child("first", "form.txt", "form");
    let second = child("second", "store.txt", "storage");
    let conflict = child("conflict", "form.txt", "different form");
    let current = merge_reviewed(repo, &base, &first, &runner).unwrap();
    let merged = merge_reviewed(repo, &current, &second, &runner).unwrap();
    assert_eq!(git(&["show", &format!("{merged}:form.txt")]), "form");
    assert_eq!(git(&["show", &format!("{merged}:store.txt")]), "storage");
    assert_eq!(
        merge_reviewed(repo, &current, &second, &runner).unwrap(),
        merged
    );
    assert!(merge_reviewed(repo, &merged, &conflict, &runner).is_err());
    assert_eq!(git(&["rev-parse", "HEAD"]), base);
    assert!(git(&["status", "--porcelain"]).is_empty());
}
