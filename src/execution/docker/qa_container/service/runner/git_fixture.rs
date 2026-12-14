use std::time::Duration;

use super::super::super::denied;
use super::exec::run_driver_exec;
use crate::execution::errors::ExecutionError;
use crate::runtime_qa::desktop_git_fixture::PRIVATE_CHECKOUT;

pub(super) async fn materialize(
    docker: &bollard::Docker,
    container_id: &str,
    fixture: crate::runtime_qa::desktop_git_fixture::DesktopGitFixture<'_>,
    timeout: Duration,
    cancel: &mut tokio::sync::watch::Receiver<bool>,
) -> Result<(), ExecutionError> {
    // The approved build snapshot already verified the bundle bytes and is
    // read-only here. Clone into private tmpfs as the runtime user.
    let empty_offline =
        fixture == crate::runtime_qa::desktop_git_fixture::DesktopGitFixture::EmptyOffline;
    let setup_timeout = if empty_offline {
        timeout.min(Duration::from_secs(10))
    } else {
        timeout
    };
    let deadline = tokio::time::Instant::now() + setup_timeout;
    if empty_offline {
        for args in [
            vec!["init", "--quiet", "--initial-branch=main", PRIVATE_CHECKOUT],
            vec![
                "-C",
                PRIVATE_CHECKOUT,
                "-c",
                "user.name=Koolade QA Fixture",
                "-c",
                "user.email=qa-fixture@example.invalid",
                "-c",
                "core.hooksPath=/dev/null",
                "commit",
                "--allow-empty",
                "--quiet",
                "-m",
                "Initial empty QA fixture",
            ],
        ] {
            let mut command = vec![
                "/usr/bin/env".to_owned(),
                "-i".to_owned(),
                "HOME=/tmp".to_owned(),
                "PATH=/usr/bin:/bin".to_owned(),
                "GIT_CONFIG_NOSYSTEM=1".to_owned(),
                "GIT_CONFIG_GLOBAL=/dev/null".to_owned(),
                "GIT_AUTHOR_DATE=2000-01-01T00:00:00Z".to_owned(),
                "GIT_COMMITTER_DATE=2000-01-01T00:00:00Z".to_owned(),
                "GIT_TERMINAL_PROMPT=0".to_owned(),
                "/usr/bin/git".to_owned(),
            ];
            command.extend(args.into_iter().map(str::to_owned));
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(denied(
                    "Desktop QA Git fixture setup exceeded its approved timeout",
                ));
            }
            let output =
                run_driver_exec(docker, container_id, command, remaining, 4096, cancel).await?;
            if output.exit_code != 0 {
                return Err(denied(
                    "Desktop QA could not create the empty offline Git fixture",
                ));
            }
        }
        return Ok(());
    }
    let crate::runtime_qa::desktop_git_fixture::DesktopGitFixture::Bundle(git_bundle) = fixture
    else {
        unreachable!()
    };
    let mut command: Vec<String> = [
        "/usr/bin/env",
        "-i",
        "HOME=/tmp",
        "PATH=/usr/bin:/bin",
        "GIT_CONFIG_NOSYSTEM=1",
        "GIT_CONFIG_GLOBAL=/dev/null",
        "/usr/bin/git",
        "-c",
        "protocol.allow=never",
        "-c",
        "protocol.file.allow=always",
        "-c",
        "core.hooksPath=/dev/null",
        "clone",
        "--quiet",
        "--no-local",
        "--no-tags",
        "--no-recurse-submodules",
        "--branch",
        "main",
        "--",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    command.push(format!("/workspace/{git_bundle}"));
    command.push(PRIVATE_CHECKOUT.into());
    let output = run_driver_exec(docker, container_id, command, timeout, 4096, cancel).await?;
    if output.exit_code != 0 {
        return Err(denied(
            "Desktop QA could not open the approved Git bundle's local main branch",
        ));
    }
    let branch = run_driver_exec(
        docker,
        container_id,
        [
            "/usr/bin/env",
            "-i",
            "HOME=/tmp",
            "GIT_CONFIG_NOSYSTEM=1",
            "GIT_CONFIG_GLOBAL=/dev/null",
            "/usr/bin/git",
            "-C",
            PRIVATE_CHECKOUT,
            "symbolic-ref",
            "--quiet",
            "HEAD",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
        deadline.saturating_duration_since(tokio::time::Instant::now()),
        4096,
        cancel,
    )
    .await?;
    if branch.exit_code != 0 || branch.stdout != b"refs/heads/main\n" {
        return Err(denied(
            "Desktop QA Git fixture must produce a local main branch",
        ));
    }
    Ok(())
}
