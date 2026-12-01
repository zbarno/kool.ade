use std::time::Duration;

use super::super::super::denied;
use super::exec::run_driver_exec;
use crate::execution::errors::ExecutionError;
use crate::runtime_qa::desktop_git_fixture::PRIVATE_CHECKOUT;

pub(super) async fn materialize(
    docker: &bollard::Docker,
    container_id: &str,
    git_bundle: &str,
    timeout: Duration,
    cancel: &mut tokio::sync::watch::Receiver<bool>,
) -> Result<(), ExecutionError> {
    // The approved build snapshot already verified the bundle bytes and is
    // read-only here. Clone into private tmpfs as the runtime user.
    let deadline = tokio::time::Instant::now() + timeout;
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
