//! Linux planning compiler. The image and compiler program come from the app.
//! Task source is bounded private stdin and is never a command argument.
use crate::{
    core::executable_workflow::{PlannedGraph, SourceFile, WorkflowSource},
    execution::docker::{
        engine::{DockerEndpoint, HostPlatform},
        images::{ImageLock, RuntimeProfile},
    },
};
use bollard::{
    Docker,
    container::LogOutput,
    models::{ContainerCreateBody, HostConfig, HostConfigLogConfig},
    query_parameters::{AttachContainerOptionsBuilder, RemoveContainerOptionsBuilder},
};
use futures_util::TryStreamExt;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

pub mod shadow;

const MAX_SOURCE_BYTES: usize = 65_536;
const COMPILER: &str = include_str!("../../containers/workflow-compiler/compiler.py");

#[derive(Debug)]
pub(crate) struct InvalidSource(pub String);

impl std::fmt::Display for InvalidSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "workflow source rejected: {}", self.0)
    }
}

impl std::error::Error for InvalidSource {}

pub async fn compile(file: SourceFile, source: &str) -> anyhow::Result<String> {
    Ok(compile_validated(file, source).await?.0)
}

async fn compile_validated(
    file: SourceFile,
    source: &str,
) -> anyhow::Result<(String, PlannedGraph)> {
    let (result, graph) = compile_candidate(file, source).await?;
    graph.validate_phase_contract(file).map_err(InvalidSource)?;
    Ok((result, graph))
}

/// Decode the bounded compiler output. The workflow author checks its assigned
/// template and phase contract before admitting a candidate to the store.
pub(crate) async fn compile_candidate(
    file: SourceFile,
    source: &str,
) -> anyhow::Result<(String, PlannedGraph)> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(InvalidSource("source exceeds the compiler limit".into()).into());
    }
    let endpoint = DockerEndpoint::from_process_environment(HostPlatform::Linux)?;
    let docker = endpoint.connect()?;
    let info = docker.info().await?;
    let options = info.security_options.unwrap_or_default();
    for required in ["name=rootless", "name=seccomp"] {
        anyhow::ensure!(
            options
                .iter()
                .any(|value| value.split(',').any(|part| part == required)),
            "workflow compilation requires rootless Docker with seccomp"
        );
    }
    let image = ImageLock::bundled()?.select(
        RuntimeProfile::Python,
        info.architecture.as_deref().unwrap_or(""),
    )?;
    let filename = match file {
        SourceFile::Planning => "planning.py",
        SourceFile::Implementation => "implementation.py",
    };
    let body = ContainerCreateBody {
        image: Some(image.reference),
        user: Some(image.runtime_user),
        working_dir: Some("/".into()),
        entrypoint: Some(vec![
            "/usr/local/bin/python3".into(),
            "-I".into(),
            "-B".into(),
            "-c".into(),
            format!("import signal\nsignal.alarm(12)\n{COMPILER}"),
            filename.into(),
        ]),
        open_stdin: Some(true),
        stdin_once: Some(true),
        attach_stdin: Some(true),
        attach_stderr: Some(true),
        attach_stdout: Some(true),
        tty: Some(false),
        host_config: Some(HostConfig {
            network_mode: Some("none".into()),
            readonly_rootfs: Some(true),
            privileged: Some(false),
            cap_drop: Some(vec!["ALL".into()]),
            security_opt: Some(vec!["no-new-privileges:true".into()]),
            pids_limit: Some(16),
            memory: Some(64 * 1024 * 1024),
            memory_swap: Some(64 * 1024 * 1024),
            cpu_period: Some(100_000),
            cpu_quota: Some(50_000),
            log_config: Some(HostConfigLogConfig {
                typ: Some("none".into()),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    let id = docker.create_container(None, body).await?.id;
    anyhow::ensure!(!id.is_empty(), "compiler container creation returned no ID");
    let result = tokio::time::timeout(Duration::from_secs(15), run(&docker, &id, source)).await;
    docker
        .remove_container(
            &id,
            Some(
                RemoveContainerOptionsBuilder::default()
                    .force(true)
                    .v(true)
                    .build(),
            ),
        )
        .await?;
    let result = result??;
    let graph = PlannedGraph::from_compiler(result.as_bytes(), &WorkflowSource::new(file, source))
        .map_err(InvalidSource)?;
    Ok((result, graph))
}

async fn run(docker: &Docker, id: &str, source: &str) -> anyhow::Result<String> {
    docker.start_container(id, None).await?;
    let mut attached = docker
        .attach_container(
            id,
            Some(
                AttachContainerOptionsBuilder::default()
                    .stdin(true)
                    .stdout(true)
                    .stderr(true)
                    .stream(true)
                    .build(),
            ),
        )
        .await?;
    attached.input.write_all(source.as_bytes()).await?;
    attached.input.shutdown().await?;
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    while let Some(frame) = attached.output.try_next().await? {
        match frame {
            LogOutput::StdOut { message } if stdout.len() + message.len() <= 512 * 1024 => {
                stdout.extend_from_slice(&message)
            }
            LogOutput::StdErr { message } if stderr.len() + message.len() <= 4096 => {
                stderr.extend_from_slice(&message)
            }
            _ => anyhow::bail!("unexpected or oversized workflow compiler output"),
        }
    }
    let state = docker.inspect_container(id, None).await?.state;
    let exit = state
        .filter(|s| s.running == Some(false))
        .and_then(|s| s.exit_code);
    if exit != Some(0) {
        if exit == Some(1)
            && let Ok(detail) = serde_json::from_slice::<serde_json::Value>(&stderr)
            && detail["stage"] == "source_validation"
            && let Some(message) = detail["message"].as_str()
        {
            return Err(InvalidSource(message.into()).into());
        }
        anyhow::bail!("workflow compiler stopped unexpectedly (exit code {exit:?})");
    }
    Ok(String::from_utf8(stdout)?)
}
