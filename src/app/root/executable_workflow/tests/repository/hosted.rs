//! The rootless Feature fixture exercises hosted Git identity against a local bare repository.
use crate::test_support::ProcessEnvironmentGuard;
use std::{fs, path::Path, process::Command};

fn git(dir: &Path, args: &[&str]) -> anyhow::Result<()> {
    let out = Command::new("git").current_dir(dir).args(args).output()?;
    anyhow::ensure!(
        out.status.success(),
        "fixture git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(())
}

pub(super) fn install(
    checkout: &Path,
    root: &Path,
    env: &mut ProcessEnvironmentGuard,
) -> anyhow::Result<String> {
    let bin = root.join("fixture-bin");
    fs::create_dir(&bin)?;
    let ssh = bin.join("ssh");
    fs::write(
        &ssh,
        r#"#!/bin/sh
set -eu
remote="$(dirname "$0")/../fixture.git"
case "$*" in
    *"git-upload-pack '/fixture/feature-workflow.git'") exec git-upload-pack "$remote" ;;
    *"git-receive-pack '/fixture/feature-workflow.git'") exec git-receive-pack "$remote" ;;
    *) exit 1 ;;
esac
"#,
    )?;
    // Every PR command resolves only against the fixture repository and local PR record.
    let gh = bin.join("gh");
    fs::write(&gh, include_bytes!("hosted/gh.py"))?;
    anyhow::ensure!(
        Command::new("chmod")
            .arg("700")
            .args([&ssh, &gh])
            .status()?
            .success(),
        "fixture commands must be executable"
    );
    let paths = std::env::var_os("PATH").unwrap_or_default();
    env.set(
        "PATH",
        std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&paths)))?,
    );
    env.set("GIT_SSH_COMMAND", &ssh);
    env.set("GIT_SSH_VARIANT", "ssh");
    let url = "ssh://git@github.com/fixture/feature-workflow.git";
    git(root, &["init", "--bare", "-b", "main", "fixture.git"])?;
    git(checkout, &["remote", "add", "origin", url])?;
    git(checkout, &["push", "origin", "main"])?;
    git(checkout, &["remote", "set-head", "origin", "--auto"])?;
    Ok(url.to_owned())
}

pub(super) fn push_source(repo: &Path) -> anyhow::Result<()> {
    git(repo, &["push", "origin", "work-base"])
}

pub(super) fn push_main(repo: &Path) -> anyhow::Result<()> {
    git(repo, &["push", "origin", "main"])
}

pub(super) fn verify_delivery(
    app: &mut super::KooladeApp,
    store: &crate::artifacts::planning_store::PlanningStore,
    key: super::DefinitionKey,
    execution: uuid::Uuid,
    node: &str,
    subject: &str,
    repo: &Path,
) {
    use super::{PlanningStage, WorkflowJournal, feature, until};
    use crate::ui::Surface;
    let (scope, approved) = app
        .workflow_publication_readiness(key, execution, subject)
        .unwrap();
    assert!(!approved);
    assert!(
        app.authorize_workflow_publication(key, execution, subject, &"0".repeat(64))
            .is_err()
    );
    app.authorize_workflow_publication(key, execution, subject, &scope)
        .unwrap();
    assert!(
        app.workflow_publication_readiness(key, execution, subject)
            .unwrap()
            .1
    );
    // Exercise the crash window after the remote accepts the write, before
    // the native scheduler can record any response from its worker.
    let fixture = std::path::PathBuf::from(std::env::var_os("KOOLADE_HOME").unwrap());
    let journal = WorkflowJournal::open(store, key, execution).unwrap();
    if fixture.join("lose-create-response").is_file() {
        assert!(
            feature::publication::deliver(store, repo, key, execution, subject, Default::default())
                .is_err()
        );
        assert!(fixture.join("fixture-pr.json").is_file());

        assert!(
            !journal
                .read()
                .unwrap()
                .iter()
                .any(|e| matches!(e.transition, super::Transition::PullRequestOpened { .. }))
        );
        fs::write(fixture.join("delay-list"), b"").unwrap();
        restart(app);
        until(
            app,
            |s| matches!(s, PlanningStage::PublicationPending { reason, .. } if reason.contains("outcome is unknown")),
        );
        fs::remove_file(fixture.join("delay-list")).unwrap();
        restart(app);
    }
    until(app, |s| {
        if let PlanningStage::PublicationPending { reason, .. } = s {
            assert!(
                fixture.join("lose-create-response").is_file()
                    && reason.contains("outcome is unknown"),
                "unexpected pending publication: {reason}"
            );
        }
        matches!(s, PlanningStage::PullRequestOpened { .. })
    });
    let history = journal.read().unwrap();
    let view = crate::core::executable_workflow::ExecutionView::replay(
        &crate::core::executable_workflow::StoredDefinition::load(store, key)
            .unwrap()
            .graph,
        execution,
        &history,
    )
    .unwrap();
    assert!(view.completed);
    let result = &view.artifacts[node]["pull_request_ref"];
    let presentation = feature::read_presentation(store, key, execution, node, result).unwrap();
    let url = "https://github.com/fixture/feature-workflow/pull/1";
    assert!(presentation.contains(url));
    if fixture.join("lose-create-response").is_file() {
        let observer = "observe_hosted_checks";
        let checks = &view.artifacts[observer]["hosted_checks_ref"];
        assert!(history.iter().any(|event| matches!(&event.transition,
            super::Transition::HostedChecksObserved {node, publication, digest}
                if node == observer && publication == result && digest == checks)));
        assert_eq!(
            feature::read_presentation(store, key, execution, observer, checks).unwrap(),
            "Hosted checks were pending when observed"
        );
    }
    let reopened = crate::artifacts::planning_store::PlanningStore::new(
        store.project_id,
        &store.root,
        store.mode,
    );
    assert_eq!(
        feature::publication::deliver(
            &reopened,
            repo,
            key,
            execution,
            subject,
            std::sync::Arc::default()
        )
        .unwrap(),
        PlanningStage::PullRequestOpened { url: url.into() }
    );
    assert_eq!(journal.read().unwrap().len(), history.len());
    assert_eq!(
        fs::read_to_string(fixture.join("create-calls")).unwrap(),
        "create\n"
    );
    if fixture.join("lose-create-response").is_file() {
        assert_eq!(
            fs::read_to_string(fixture.join("hosted-check-queries")).unwrap(),
            "observe\n"
        );
    }
}

fn restart(app: &mut super::KooladeApp) {
    *app = super::board_tests::restart_fixture(std::mem::take(app));
    let super::Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    project.planning_work =
        crate::core::planning_work::load(&project.state.planning_store).unwrap();
}
