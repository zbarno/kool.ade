use std::time::{Duration, Instant};

use super::stream::{ClaudeEvent, command_with_access, parse_event, prompt_input};
use super::{CLAUDE_MODEL_ENV, ClaudeHarness};
use crate::error::AppError;
use crate::harness::pi_proc::{PollState, StreamEvt};
use crate::harness::{
    AiHarness, HarnessOutcome, LivePost, LiveProgress, ModelCallUsage, PlanningRequest,
};

impl AiHarness for ClaudeHarness {
    fn label(&self) -> String {
        match self.check_available() {
            Ok(version) => format!("claude {version}"),
            Err(AppError::HarnessNotFound { .. }) => "claude (not installed)".into(),
            Err(error) => format!("claude (unavailable: {})", error.headline()),
        }
    }

    fn check_available(&self) -> Result<String, AppError> {
        Self::checked_binary(&Self::locate_binary()?)
    }

    fn execute(&self, request: &PlanningRequest) -> Result<HarnessOutcome, AppError> {
        self.execute_with_model(request, None)
    }

    fn execute_with_model(
        &self,
        request: &PlanningRequest,
        model: Option<&str>,
    ) -> Result<HarnessOutcome, AppError> {
        if let Some(reason) =
            crate::harness::execution_security::task_execution_block_reason("claude")
        {
            return Err(AppError::Other(format!("{reason} No CLI was started.")));
        }
        crate::harness::validate_reasoning_level("claude", &request.reasoning_level)?;
        crate::harness::require_application_implementation_boundary("Claude Code", request)?;
        let boundary = crate::harness::execution_security::ApplicationBoundary::new(request)
            .map_err(|error| {
                AppError::Other(format!("Cannot start Kool.ad/e sandbox: {error:#}"))
            })?;
        let prompt_body = boundary.prompt_body(&request.prompt_body);
        let binary = Self::locate_binary()?.canonicalize().map_err(|error| {
            AppError::Other(format!("Cannot resolve Claude Code executable: {error}"))
        })?;
        let version = Self::checked_binary(&binary)?;
        let argv = command_with_access(&binary, request, boundary.access());
        let developer = developer_instructions(request, boundary.system_policy());
        let mut argv = argv;
        argv.extend(["--append-system-prompt".into(), developer]);
        let requested_model = model.map(str::to_owned).or_else(|| {
            std::env::var(CLAUDE_MODEL_ENV)
                .ok()
                .filter(|model| !model.trim().is_empty())
        });
        if let Some(model) = &requested_model {
            argv.extend(["--model".into(), model.clone()]);
        }
        let effort = normalize_effort(&request.reasoning_level);
        argv.extend(["--effort".into(), effort.into()]);
        let mut child_env = Vec::new();
        boundary
            .configure(
                crate::harness::execution_security::CliProvider::Claude,
                &mut argv,
                &mut child_env,
            )
            .map_err(|error| {
                AppError::Other(format!("Cannot configure Claude sandbox tools: {error:#}"))
            })?;
        boundary.set_telemetry_model(requested_model.as_deref());
        let provider = crate::harness::execution_security::CliProvider::Claude;
        let evidence = crate::harness::execution_security::ProfileProbeEvidence::probe(
            provider, &binary, version,
        )
        .map_err(AppError::from_provider_profile_error)?;
        let launch =
            crate::harness::execution_security::ValidatedProviderLaunch::bind_for_workspace_with_access(
                evidence,
                request.mode,
                boundary.access(),
                argv,
                boundary.working_directory(),
                child_env,
                &request.repo_root,
            )
            .map_err(|error| {
                AppError::Other(format!("Claude launch profile is invalid: {error}"))
            })?;
        let launch_profile = launch.telemetry(
            request
                .prompt_manifest
                .as_ref()
                .map(|manifest| manifest.role_version.as_str()),
        );

        let task = launch.spawn_with_input(
            boundary.working_directory(),
            Some(prompt_input(&prompt_body)),
        )?;
        let deadline = Instant::now() + request.timeout;
        let mut stderr = Vec::new();
        let mut exit_status = None;
        let mut final_text = String::new();
        let mut posts = Vec::new();
        let started_at = chrono::Utc::now();
        let started = Instant::now();
        let mut model_name = requested_model.clone();
        let mut model_calls = Vec::new();
        let mut telemetry = crate::harness::ActivityTelemetry {
            started_ms: Some(started_at.timestamp_millis()),
            launch_profile: Some(launch_profile),
            ..Default::default()
        };

        loop {
            if request.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                task.kill();
                let _ = task.settle(Duration::from_secs(3));
                return Err(AppError::HarnessFailed {
                    reason: "cancelled by user".into(),
                    stderr_tail: stderr_tail(&stderr),
                });
            }
            if Instant::now() >= deadline {
                task.kill();
                let _ = task.settle(Duration::from_secs(3));
                return Err(AppError::HarnessTimedOut {
                    secs: request.timeout.as_secs(),
                });
            }
            match task.poll_next(Duration::from_millis(200)) {
                Ok(StreamEvt::Stdout(line)) => {
                    telemetry.updated_ms = Some(chrono::Utc::now().timestamp_millis());
                    telemetry.updates += 1;
                    if let Some(event) = parse_event(&line) {
                        match event {
                            ClaudeEvent::Text(text) => final_text = text,
                            ClaudeEvent::Tool(name) => posts.push(name),
                            ClaudeEvent::Completed {
                                text,
                                input,
                                output,
                                cost,
                            } => {
                                final_text = text;
                                let end = chrono::Utc::now();
                                model_calls.push(ModelCallUsage {
                                    call_id: format!("claude:call-{}", model_calls.len()),
                                    provider: Some("anthropic".into()),
                                    model: model_name.clone(),
                                    requested_model: requested_model.clone(),
                                    input_tokens: input,
                                    output_tokens: output,
                                    total_tokens: input.zip(output).map(|(i, o)| i + o),
                                    estimated_cost_usd_micros: cost,
                                    started_at: Some(started_at),
                                    ended_at: Some(end),
                                    duration_millis: Some(started.elapsed().as_millis() as u64),
                                    stop_reason: Some("completed".into()),
                                    ..Default::default()
                                });
                            }
                            ClaudeEvent::Usage { model, .. } => {
                                model_name = model.or_else(|| model_name.clone());
                            }
                            ClaudeEvent::Failure(reason) => {
                                return Err(AppError::HarnessFailed {
                                    reason,
                                    stderr_tail: stderr_tail(&stderr),
                                });
                            }
                            ClaudeEvent::Other => {}
                        }
                        let _ = request.progress_tx.send(snapshot(
                            &telemetry,
                            &model_calls,
                            &posts,
                            &final_text,
                        ));
                    }
                }
                Ok(StreamEvt::Stderr(line)) => {
                    stderr.push(line);
                    if stderr.len() > 100 {
                        stderr.remove(0);
                    }
                }
                Ok(StreamEvt::Exited(success)) => exit_status = Some(success),
                Err(PollState::Closed) => break,
                Err(PollState::Pending) => {}
            }
        }
        if exit_status != Some(true) {
            return Err(AppError::HarnessFailed {
                reason: if exit_status == Some(false) {
                    "Claude Code exited with a failure status".into()
                } else {
                    "Claude Code output stream ended before process completion".into()
                },
                stderr_tail: stderr_tail(&stderr),
            });
        }
        if final_text.trim().is_empty() {
            return Err(AppError::HarnessFailed {
                reason: "Claude Code completed without a final result".into(),
                stderr_tail: stderr_tail(&stderr),
            });
        }
        telemetry.finished_ms = Some(chrono::Utc::now().timestamp_millis());
        let _ = request
            .progress_tx
            .send(snapshot(&telemetry, &model_calls, &posts, &final_text));
        Ok(HarnessOutcome {
            final_text,
            envelope: None,
            stderr_tail: stderr_tail(&stderr),
        })
    }
}

pub(in crate::harness) fn developer_instructions(
    request: &PlanningRequest,
    boundary_policy: &str,
) -> String {
    format!(
        "Kool.ad/e owns task lifecycle, source and destination branches, approvals, Git operations, and publication. Never switch branches, commit, push, open a pull request, or publish. Work only on the task requested below and return its required structured result.\n\n{}\n\n{}",
        request.system_instructions, boundary_policy
    )
}

fn normalize_effort(value: &str) -> &'static str {
    match value.to_ascii_lowercase().as_str() {
        "low" => "low",
        "high" => "high",
        "xhigh" => "xhigh",
        "max" => "max",
        _ => "medium",
    }
}

fn snapshot(
    telemetry: &crate::harness::ActivityTelemetry,
    model_calls: &[ModelCallUsage],
    names: &[String],
    response: &str,
) -> LiveProgress {
    LiveProgress {
        telemetry: telemetry.clone(),
        model_calls: model_calls.to_vec(),
        posts: names
            .iter()
            .enumerate()
            .map(|(index, name)| LivePost {
                id: (0, index),
                kind: "tool".into(),
                text: name.clone(),
                recorded_at_ms: None,
                run_id: None,
            })
            .collect(),
        activity: names.last().cloned(),
        response: response.to_owned(),
        ..LiveProgress::default()
    }
}

fn stderr_tail(lines: &[String]) -> String {
    let joined = lines.join("\n");
    const LIMIT: usize = 16_000;
    if joined.chars().count() <= LIMIT {
        return joined;
    }
    let mut tail = joined.chars().rev().take(LIMIT).collect::<Vec<_>>();
    tail.reverse();
    tail.into_iter().collect()
}
