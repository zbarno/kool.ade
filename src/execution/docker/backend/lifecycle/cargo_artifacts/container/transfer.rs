use super::MAX_ARCHIVE_BYTES;
use bollard::{
    container::LogOutput,
    exec::{CreateExecOptions, StartExecOptions, StartExecResults},
};
use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;

async fn clear_target(
    backend: &crate::execution::docker::backend::DockerExecutionBackend,
    container_id: &str,
) -> anyhow::Result<()> {
    run_container_command(backend, container_id, None, vec!["/bin/sh".into(), "-c".into(), "find /run/koolade-runtime-qa/cargo-target -mindepth 1 -maxdepth 1 -exec rm -rf -- {} +".into()]).await
}

pub(super) async fn discard_cache_target(
    backend: &crate::execution::docker::backend::DockerExecutionBackend,
    container_id: &str,
    deadline: tokio::time::Instant,
) -> Result<(), crate::execution::errors::ExecutionError> {
    let cleanup_deadline =
        deadline.min(tokio::time::Instant::now() + std::time::Duration::from_secs(10));
    match tokio::time::timeout_at(cleanup_deadline, clear_target(backend, container_id)).await {
        Ok(Ok(())) => Ok(()),
        _ => Err(crate::execution::errors::ExecutionError::new(
            crate::execution::errors::ExecutionErrorKind::WorkerDisconnected,
            "A partial Cargo cache restore could not be cleared safely",
            true,
        )),
    }
}

pub(super) async fn refresh_workspace_mtimes(
    backend: &crate::execution::docker::backend::DockerExecutionBackend,
    container_id: &str,
) -> anyhow::Result<()> {
    run_container_command(
        backend,
        container_id,
        None,
        vec![
            "/bin/sh".into(),
            "-c".into(),
            "set -eu; fresh=$(date +%s.%N); find /workspace -path /workspace/.git -prune -o -type f -exec touch -c -d \"@$fresh\" -- {} +".into(),
        ],
    )
    .await
}

pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) async fn invalidate_workspace_outputs(
    backend: &crate::execution::docker::backend::DockerExecutionBackend,
    container_id: &str,
) -> anyhow::Result<()> {
    run_container_command(
        backend,
        container_id,
        Some("/workspace"),
        vec![
            "env".into(),
            "CARGO_TARGET_DIR=/run/koolade-runtime-qa/cargo-target".into(),
            "cargo".into(),
            "clean".into(),
            "--workspace".into(),
            "--offline".into(),
            "--locked".into(),
        ],
    )
    .await?;
    refresh_workspace_mtimes(backend, container_id).await
}

async fn run_container_command(
    backend: &crate::execution::docker::backend::DockerExecutionBackend,
    container_id: &str,
    working_dir: Option<&str>,
    cmd: Vec<String>,
) -> anyhow::Result<()> {
    let exec = backend
        .docker
        .create_exec(
            container_id,
            CreateExecOptions::<String> {
                attach_stdin: Some(false),
                attach_stdout: Some(false),
                attach_stderr: Some(true),
                cmd: Some(cmd),
                working_dir: working_dir.map(str::to_owned),
                user: Some("10001:10001".into()),
                privileged: Some(false),
                ..Default::default()
            },
        )
        .await?;
    let StartExecResults::Attached {
        mut output,
        mut input,
    } = backend
        .docker
        .start_exec(
            &exec.id,
            Some(StartExecOptions {
                detach: false,
                tty: false,
                output_capacity: Some(16 * 1024),
            }),
        )
        .await?
    else {
        anyhow::bail!("Cargo cache maintenance did not attach")
    };
    input.shutdown().await?;
    while output.next().await.transpose()?.is_some() {}
    loop {
        let status = backend.docker.inspect_exec(&exec.id).await?;
        if status.exit_code.is_some() || status.running == Some(false) {
            anyhow::ensure!(
                status.exit_code == Some(0),
                "Cargo cache maintenance failed"
            );
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
}

pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) async fn download_target(
    backend: &crate::execution::docker::backend::DockerExecutionBackend,
    container_id: &str,
) -> anyhow::Result<Vec<u8>> {
    let exec = backend
        .docker
        .create_exec(
            container_id,
            CreateExecOptions::<String> {
                attach_stdin: Some(false),
                attach_stdout: Some(true),
                attach_stderr: Some(true),
                cmd: Some(vec![
                    "/bin/sh".into(),
                    "-c".into(),
                    "set -eu; cd /run/koolade-runtime-qa/cargo-target; set --; [ ! -d debug ] || set -- \"$@\" debug; [ ! -d release ] || set -- \"$@\" release; [ \"$#\" -gt 0 ]; exec tar --create --use-compress-program='gzip -1' --hard-dereference --file=- \"$@\"".into(),
                ]),
                user: Some("10001:10001".into()),
                privileged: Some(false),
                ..Default::default()
            },
        )
        .await?;
    let StartExecResults::Attached {
        mut output,
        mut input,
    } = backend
        .docker
        .start_exec(
            &exec.id,
            Some(StartExecOptions {
                detach: false,
                tty: false,
                output_capacity: Some(64 * 1024),
            }),
        )
        .await?
    else {
        anyhow::bail!("Cargo target archive did not attach")
    };
    input.shutdown().await?;
    let mut archive = Vec::new();
    while let Some(message) = output.next().await.transpose()? {
        if let LogOutput::StdOut { message } = message {
            anyhow::ensure!(
                archive.len().saturating_add(message.len()) as u64 <= MAX_ARCHIVE_BYTES,
                "Cargo target archive exceeds limit"
            );
            archive.extend_from_slice(&message);
        }
    }
    loop {
        let status = backend.docker.inspect_exec(&exec.id).await?;
        if status.exit_code.is_some() || status.running == Some(false) {
            anyhow::ensure!(
                status.exit_code == Some(0),
                "Cargo target archive command failed"
            );
            return Ok(archive);
        }
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
}
