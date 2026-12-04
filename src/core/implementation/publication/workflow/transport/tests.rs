use super::*;
use crate::artifacts::planning_store::StoreMode;
use std::{
    cell::Cell,
    fs,
    os::unix::fs::PermissionsExt,
    sync::{Arc, atomic::AtomicBool},
};

/// Cover the durable Create PR marker, actual gh argument boundary, and recovery after
/// a remote accept followed by a lost response. A pure validator cannot exercise that
/// ordering across processes. Uses a disposable store and POSIX shell, no network or Docker.
#[test]
fn ambiguous_create_recovers_only_its_original_reviewed_pr() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path();
    let store = PlanningStore::new(
        uuid::Uuid::new_v4(),
        path.join("store"),
        StoreMode::ManagedLocal,
    );
    let gh = path.join("gh");
    fs::write(
        &gh,
        r#"#!/bin/sh
set -eu
case "$2" in
  list) if test -f visible; then cat listed.json; else echo '[]'; fi ;;
  create)
    test "$3" = --repo && test "$4" = github.com/example/project
    test "$5" = --head && test "$6" = koolade/example
    test "$7" = --base && test "$8" = main
    test "$9" = --title && test "${10}" = 'Reviewed change'
    test "${11}" = --body-file && cmp "${12}" approved-body
    echo accepted >> calls
    exit 1 ;;
  view)
    test "${7}" = 'url,state,number,headRefOid,baseRefOid,baseRefName,mergedAt,headRefName,isCrossRepository,title,body'
    cat inspected.json ;;
  *) exit 2 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o700)).unwrap();
    let head = "a".repeat(40);
    let base = "b".repeat(40);
    let url = "https://github.com/example/project/pull/9";
    let body = "Reviewed change\n\nSynthetic body.\n";
    let title = "Reviewed change";
    let json = |file: &str, value: serde_json::Value| {
        fs::write(path.join(file), serde_json::to_vec(&value).unwrap()).unwrap()
    };
    fs::write(path.join("approved-body"), body).unwrap();
    json(
        "listed.json",
        serde_json::json!([{"url":url,"state":"OPEN"}]),
    );
    let inspection = |fork, head: &str| {
        serde_json::json!({
            "url":url,"state":"OPEN","number":9,"headRefOid":head,"baseRefOid":base,
            "baseRefName":"main","isCrossRepository":fork,"headRefName":"koolade/example",
            "title":title,"body":body
        })
    };
    json("inspected.json", inspection(false, &head));
    let runner = Runner {
        gh: gh.to_str().unwrap().into(),
        runtime_config_source: None,
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(30),
        cancel: Arc::new(AtomicBool::new(false)),
        progress: std::sync::mpsc::channel().0,
        authorization_verifier: None,
    };
    let target = HostedPullRequest {
        checkout: path,
        repository: "github.com/example/project",
        head_branch: "koolade/example",
        base_branch: "main",
        head_sha: &head,
        base_sha: &base,
    };
    let pushes = Cell::new(0);
    let attempt = || {
        publish(
            Request {
                store: &store,
                target: &target,
                runner: &runner,
                title,
                body,
                attempt_path: "workflows/fixture/create-attempt.json",
                expected_attempt: b"synthetic approved scope",
            },
            || {
                pushes.set(pushes.get() + 1);
                Ok(())
            },
            || Ok(()),
        )
    };
    assert!(attempt().is_err());
    assert_eq!(
        fs::read_to_string(path.join("calls")).unwrap(),
        "accepted\n"
    );
    assert!(
        attempt()
            .unwrap_err()
            .to_string()
            .contains("outcome is unknown")
    );
    fs::write(path.join("visible"), b"").unwrap();
    assert_eq!(attempt().unwrap(), (url.to_owned(), 9));
    json("inspected.json", inspection(false, &base));
    assert!(attempt().unwrap_err().to_string().contains("head differs"));
    json("inspected.json", inspection(true, &head));
    assert!(
        attempt()
            .unwrap_err()
            .to_string()
            .contains("differs from the approved proposal")
    );
    assert_eq!(pushes.get(), 1);
    assert_eq!(
        fs::read_to_string(path.join("calls")).unwrap(),
        "accepted\n"
    );
}
