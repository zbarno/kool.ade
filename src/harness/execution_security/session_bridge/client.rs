use super::{
    BridgeRequest, DependencyRelayStart, DependencyRelayStartResponse, MESSAGE_LIMIT,
    PlannerReferenceRequest, PlannerReferenceResponse, RetryExpiryRequest, SessionBinding,
    ToolRequest, ToolResponse,
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    time::Duration,
};

pub(in super::super) fn call(
    config_path: &Path,
    binding: &SessionBinding,
    command: &str,
    timeout_seconds: u64,
) -> anyhow::Result<ToolResponse> {
    call_with_strategy(config_path, binding, command, timeout_seconds, None)
}

pub(in super::super) fn call_with_strategy(
    config_path: &Path,
    binding: &SessionBinding,
    command: &str,
    timeout_seconds: u64,
    diagnostic_strategy: Option<&str>,
) -> anyhow::Result<ToolResponse> {
    call_with_read_timeout(
        config_path,
        binding,
        command,
        timeout_seconds,
        diagnostic_strategy,
        Duration::from_secs(
            timeout_seconds.clamp(
                1,
                crate::harness::execution_security::MAX_COMMAND_TIMEOUT_SECONDS,
            ) + crate::harness::execution_security::BRIDGE_RESPONSE_GRACE_SECONDS,
        ),
    )
}

pub(in super::super) fn expire_retry_for_session(
    config_path: &Path,
    binding: &SessionBinding,
) -> anyhow::Result<()> {
    let socket_path = config_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("MCP config has no private parent directory"))?
        .join("e.sock");
    let mut stream = UnixStream::connect(socket_path)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let request = RetryExpiryRequest {
        session_id: binding.session_id.clone(),
        capability_id: binding.capability_id.clone(),
        task_id: binding.task_id.clone(),
        workspace_id: binding.workspace_id.clone(),
        access: binding.access.clone(),
    };
    serde_json::to_writer(&mut stream, &request)?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    let mut line = Vec::new();
    BufReader::new(stream)
        .take((MESSAGE_LIMIT + 1) as u64)
        .read_until(b'\n', &mut line)?;
    anyhow::ensure!(
        line.len() <= MESSAGE_LIMIT,
        "Execution tool response exceeds size limit"
    );
    let response: ToolResponse = serde_json::from_slice(&line)?;
    anyhow::ensure!(
        !response.is_error,
        "Retry expiry was rejected by the application session"
    );
    Ok(())
}

pub(super) fn call_with_read_timeout(
    config_path: &Path,
    binding: &SessionBinding,
    command: &str,
    timeout_seconds: u64,
    diagnostic_strategy: Option<&str>,
    read_timeout: Duration,
) -> anyhow::Result<ToolResponse> {
    let socket_path = config_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("MCP config has no private parent directory"))?
        .join("e.sock");
    let request = ToolRequest {
        session_id: binding.session_id.clone(),
        capability_id: binding.capability_id.clone(),
        task_id: binding.task_id.clone(),
        workspace_id: binding.workspace_id.clone(),
        access: binding.access.clone(),
        command: command.to_owned(),
        timeout_seconds,
        diagnostic_strategy: diagnostic_strategy.map(str::to_owned),
    };
    let mut encoded_request = serde_json::to_vec(&request)?;
    encoded_request.push(b'\n');
    if encoded_request.len() > MESSAGE_LIMIT {
        let expiry = expire_retry_for_session(config_path, binding);
        let mut response = ToolResponse {
            stdout: "Execution tool request exceeds size limit; command was not executed.".into(),
            stderr: String::new(),
            exit_code: None,
            is_error: true,
        };
        if let Err(error) = expiry {
            response.stderr =
                format!("Could not expire the application-owned focused retry: {error:#}");
        }
        return Ok(response);
    }
    let mut stream = UnixStream::connect(socket_path)?;
    stream.set_read_timeout(Some(read_timeout))?;
    stream.write_all(&encoded_request)?;
    stream.flush()?;
    let mut line = Vec::new();
    BufReader::new(stream)
        .take((MESSAGE_LIMIT + 1) as u64)
        .read_until(b'\n', &mut line)
        .map_err(|error| {
            if matches!(
                error.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            ) {
                anyhow::Error::new(
                    crate::harness::execution_security::SessionResponseReadTimeout(error),
                )
            } else {
                anyhow::Error::new(error)
            }
        })?;
    anyhow::ensure!(
        line.len() <= MESSAGE_LIMIT,
        "Execution tool response exceeds size limit"
    );
    Ok(serde_json::from_slice(&line)?)
}

pub(crate) fn request_dependency(
    config_path: &Path,
    binding: &SessionBinding,
    need: crate::harness::DependencyNeed,
) -> anyhow::Result<DependencyRelayStartResponse> {
    let socket_path = config_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("MCP config has no private parent directory"))?
        .join("e.sock");
    let mut stream = UnixStream::connect(socket_path)?;
    let request = DependencyRelayStart {
        session_id: binding.session_id.clone(),
        capability_id: binding.capability_id.clone(),
        task_id: binding.task_id.clone(),
        workspace_id: binding.workspace_id.clone(),
        access: binding.access.clone(),
        need,
    };
    serde_json::to_writer(&mut stream, &BridgeRequest::DependencyStart(request))?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    let mut line = Vec::new();
    BufReader::new(stream)
        .take(MESSAGE_LIMIT as u64 + 1)
        .read_until(b'\n', &mut line)?;
    anyhow::ensure!(
        line.len() <= MESSAGE_LIMIT,
        "Dependency relay response exceeds the limit"
    );
    serde_json::from_slice(&line).map_err(Into::into)
}

pub(in super::super) fn request_planner_reference(
    config_path: &Path,
    binding: &SessionBinding,
    planner_binding: &crate::artifacts::reference_selection::PlannerReferenceBinding,
    offset: usize,
) -> anyhow::Result<PlannerReferenceResponse> {
    let socket_path = config_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("MCP config has no private parent directory"))?
        .join("e.sock");
    let mut stream = UnixStream::connect(socket_path)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let request = PlannerReferenceRequest {
        session_id: binding.session_id.clone(),
        capability_id: binding.capability_id.clone(),
        task_id: binding.task_id.clone(),
        workspace_id: binding.workspace_id.clone(),
        access: binding.access.clone(),
        planner_binding: planner_binding.clone(),
        offset,
    };
    serde_json::to_writer(&mut stream, &request)?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    let mut line = Vec::new();
    BufReader::new(stream)
        .take((MESSAGE_LIMIT + 1) as u64)
        .read_until(b'\n', &mut line)?;
    anyhow::ensure!(
        line.len() <= MESSAGE_LIMIT,
        "Planner reference chunk exceeds size limit"
    );
    Ok(serde_json::from_slice(&line)?)
}
