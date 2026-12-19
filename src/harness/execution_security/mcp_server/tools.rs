use super::{BoundaryAccess, ServerConfig, resource};
use serde_json::{Value, json};

mod expiry;
use expiry::{diagnose_session_error, with_expiry_diagnostic};
use std::path::{Path, PathBuf};

mod command_deferral;
mod computer_use;
mod inspection;
mod investigation;
mod planner_reference;
use inspection::{record_inspection, screenshot};

pub(super) struct CallResponse {
    pub response: Value,
    pub after_delivery: Option<InspectionAudit>,
}

pub(super) struct InspectionAudit {
    audit_root: PathBuf,
    screenshot_id: String,
}

impl InspectionAudit {
    pub(super) fn commit_after_delivery(self) {
        let _ = record_inspection(&self.audit_root, &self.screenshot_id);
    }
}

pub(super) fn list(config: &ServerConfig) -> Vec<Value> {
    if config.computer_use.is_some() {
        let mut tools = computer_use::list();
        if config.access != BoundaryAccess::ComputerUseOnly {
            tools.extend(repository_tools(config));
        }
        return tools;
    }
    if config.access == BoundaryAccess::InvestigationBroker {
        return investigation::list(config);
    }
    if config.access == BoundaryAccess::RuntimeQaScreenshotReview {
        if config
            .screenshot_access
            .as_ref()
            .is_some_and(|access| access.sha256_by_id.is_empty())
        {
            return Vec::new();
        }
        return vec![json!({
            "name": "koolade_runtime_qa_screenshot",
            "description": "Retrieve and visually inspect one hash-validated PNG screenshot from this immutable runtime QA run. Only explicitly listed screenshot IDs are available.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "screenshot_id": { "type": "string", "description": "Exact screenshot ID from the supplied evidence manifest." }
                },
                "required": ["screenshot_id"],
                "additionalProperties": false,
            }
        })];
    }
    let mut tools = repository_tools(config);
    if matches!(
        config.access,
        BoundaryAccess::ReadOnly | BoundaryAccess::Implementation
    ) && config.planner_reference.is_some()
    {
        tools.push(json!({
            "name": "koolade_planner_reference",
            "description": "Read the next bounded UTF-8 chunk from the one immutable reference explicitly selected for this Planner task. Continue with the returned next_offset until complete.",
            "inputSchema": {
                "type": "object",
                "properties": { "offset": { "type": "integer", "minimum": 0 } },
                "required": ["offset"],
                "additionalProperties": false,
            }
        }));
    }
    tools
}

fn repository_tools(config: &ServerConfig) -> Vec<Value> {
    let mut tools = vec![json!({
        "name": "koolade_bash",
        "description": match config.access {
            BoundaryAccess::ReadOnly => "Run a read-only shell command in the application-selected workspace inside Kool.ad/e's Docker planning session.".to_owned(),
            BoundaryAccess::InvestigationBroker => "Arbitrary commands are unavailable in Manager investigation sessions.".to_owned(),
            BoundaryAccess::Implementation => format!(
                "Run a shell command in the assigned task clone inside Kool.ad/e's Docker implementation session. timeout_seconds defaults to 300 seconds (maximum {}); Docker setup, command execution, and output collection all consume this budget. Omit it for short probes; batch related read-only inspections and give long checks adequate time. On task start or resume, first read the current task instructions and inspect preserved workspace changes; use `rg` for searches, with `grep` as a fallback if `rg` is unavailable. Resolve the specific reported failed check first. For a formatting-only correction, apply the reported formatting, then run standalone `cargo +1.98.1 fmt --all --check` first. Do not rerun successful checks with unchanged inputs. Before expensive verification, compare prior reports with the assignment and source, implement outstanding feasible in-scope production paths first, and batch related edits. Finish related edits and format changed Rust sources within the permitted task scope before the first expensive compilation. Select one inclusive focused test filter covering all related cases instead of running a narrow filter followed by a broader series. Continue in the same call until all feasible assigned criteria are implemented and verified or a concrete blocker applies; incomplete work or one passing test is not a reason to stop or report machine_repair. Batch related edits before compilation and focused checks. A canonical app-owned full Rust suite command is deferred by koolade_bash during implementation because Kool.ad/e runs it during final verification; use a relevant focused test unless a specific failure diagnosis or task criterion justifies the full suite. Deferred commands do not execute and produce no test result. Exact-name library tests written as `cargo [optional +1.98.1] test --locked --offline --lib <filter> -- --exact` are also deferred during implementation because they bypass bounded Rust build resources; retry with a valid `full_suite_diagnostic` justification only for intentional diagnosis or an exact task requirement. For focused Rust work, use one inclusive relevant test filter covering all related cases; avoid a separate check when that test builds affected targets unless instructions or coverage require it. Exact standalone guidance: `cargo check --locked --offline --tests` when required by instructions or coverage, and `cargo test --locked --offline --lib <filter>` for focused library tests. Run each locked offline check or focused test as the only command in its own koolade_bash call on every retry; include no edits, formatting, wrappers, or other commands. Only standalone exact commands qualify for configured build resources. For Cargo projects, before the first offline build or test in a fresh or resumed session without prepared dependency evidence, use koolade_dependency with ecosystem cargo, kind existing_restore, and command `cargo fetch --locked --offline`, using the current lock identity. `test -w PATH` exit 0 means the shell reports PATH writable; nonzero means it does not. This reports shell access to that path, not the outer host sandbox or Git metadata. Assess source writability only for assigned source paths through koolade_bash; Git metadata remains read-only. If the response times out, the command outcome may be unknown: inspect state before retrying and never blindly replay writes. Network and host credentials are unavailable. Before first compilation and again before final handoff, reconcile every current application-validated direction, including required fixture and test corrections, against the task. These current directions take priority over historical stop narratives; preserve genuine hard stops and task scope.",
                crate::harness::execution_security::MAX_COMMAND_TIMEOUT_SECONDS
            ),
            BoundaryAccess::RuntimeQaScreenshotReview => "Screenshot inspection is the only tool available in this runtime QA reviewer session.".to_owned(),
            BoundaryAccess::ComputerUseOnly => "Computer Use tools are available for this task.".to_owned(),
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "command": { "type": "string", "description": "The shell command to run inside the Docker execution session." },
                "full_suite_diagnostic": {
                    "type": "object",
                    "description": "Optional structured justification for executing an otherwise deferred canonical full-suite command to diagnose a specific failure or satisfy an exact task criterion.",
                    "properties": {
                        "kind": { "type": "string", "enum": ["failure_diagnosis", "task_requirement"] },
                        "reference": { "type": "string", "maxLength": 512 },
                        "question": { "type": "string", "maxLength": 512 }
                    },
                    "required": ["kind", "reference", "question"],
                    "additionalProperties": false
                },
                "timeout_seconds": { "type": "integer", "minimum": 1, "maximum": crate::harness::execution_security::MAX_COMMAND_TIMEOUT_SECONDS, "description": "Total seconds for Docker setup, command execution, and output collection; defaults to 300. Omit for short probes. Batch related inspections; allow adequate time for long checks." },
                "diagnostic_strategy": { "type": "string", "maxLength": 256, "description": "For a focused Rust test blocked after repeated identical compiler diagnostics or libtest failures, provide a genuinely changed diagnostic strategy. After the first actionable compiler failure, inspect exact formatted source, assert replacements match, verify resulting lines, and batch edits. Kool.ad/e stores only a digest; this does not waive gates or count as test evidence." },
            },
            "required": ["command"],
            "additionalProperties": false,
        }
    })];
    if config.access == BoundaryAccess::Implementation {
        tools.extend([
            json!({
                "name": "koolade_resource",
                "description": "Ask Kool.ad/e to retrieve one public non-package HTTPS resource. Package requests must use koolade_dependency.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "url": { "type": "string", "description": "Exact HTTPS URL." },
                        "purpose": { "type": "string", "description": "Why this task needs the resource." },
                    },
                    "required": ["url", "purpose"],
                    "additionalProperties": false,
                }
            }),
            json!({
                "name": "koolade_dependency",
                "description": "Submit a package need to Kool.ad/e Man.ager. For Cargo projects, before the first offline build or test in a fresh or resumed session without prepared dependency evidence, request ecosystem cargo, kind existing_restore, command `cargo fetch --locked --offline`, using the current lock identity. Resolve the specific reported failed check first; for formatting-only corrections, apply the reported formatting and run standalone `cargo +1.98.1 fmt --all --check` first. Do not rerun successful checks with unchanged inputs. Fetch and check commands prepare or compile code and are not test passes. Exact standalone commands: `cargo check --locked --offline --tests` when required by instructions or coverage, and `cargo test --locked --offline --lib <filter>` for focused library tests; run each separately in its own koolade_bash call. Continue code editing while dependency checks are pending; report outstanding verification honestly if packages remain unavailable. The application owns task identity and authorization; this tool cannot grant access or change sandbox permissions.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "ecosystem": { "type": "string", "enum": ["npm", "pnpm", "yarn", "cargo", "nuget", "pip", "uv", "poetry", "system", "other"] },
                        "package": { "type": "string" },
                        "version": { "type": "string" },
                        "source": { "type": "string" },
                        "command": { "type": "string", "description": "Exact package-manager command." },
                        "reason": { "type": "string", "description": "Task-specific reason for needing the package." },
                        "kind": { "type": "string", "enum": ["existing_restore", "new_project_dependency", "development_dependency", "system_tool"] },
                    },
                    "required": ["ecosystem", "command", "reason", "kind"],
                    "additionalProperties": false,
                }
            }),
        ]);
    }
    tools
}

#[cfg(test)]
pub(super) fn call(
    config_path: &Path,
    config: &ServerConfig,
    name: &str,
    arguments: &Value,
) -> Value {
    call_with_audit(config_path, config, name, arguments).response
}

pub(super) fn call_with_audit(
    config_path: &Path,
    config: &ServerConfig,
    name: &str,
    arguments: &Value,
) -> CallResponse {
    if name == "koolade_runtime_qa_screenshot"
        && config.access == BoundaryAccess::RuntimeQaScreenshotReview
    {
        return screenshot(config, arguments);
    }
    if name == "koolade_investigate" && config.access == BoundaryAccess::InvestigationBroker {
        return investigation::call(config, arguments);
    }
    if name == "koolade_planner_reference"
        && matches!(
            config.access,
            BoundaryAccess::ReadOnly | BoundaryAccess::Implementation
        )
        && config.planner_reference.is_some()
    {
        return planner_reference::call(config_path, config, arguments);
    }
    if config.computer_use.is_some() && computer_use::is_tool(name) {
        return computer_use::call(config_path, config, name, arguments);
    }
    let result = match name {
        "koolade_bash"
            if matches!(
                config.access,
                BoundaryAccess::ReadOnly | BoundaryAccess::Implementation
            ) =>
        {
            bash(config_path, config, arguments)
        }
        "koolade_resource" if config.access == BoundaryAccess::Implementation => {
            resource::fetch(config, arguments)
        }
        "koolade_dependency" if config.access == BoundaryAccess::Implementation => {
            resource::dependency(config_path, config, arguments)
        }
        _ => Err(format!(
            "Tool {name} is not available in this Kool.ad/e execution mode"
        )),
    };
    let (text, is_error) = result.unwrap_or_else(|error| (error, true));
    CallResponse {
        response: json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }),
        after_delivery: None,
    }
}

fn bash(
    config_path: &Path,
    config: &ServerConfig,
    arguments: &Value,
) -> Result<(String, bool), String> {
    let expire_retry = || -> Result<(), String> {
        if config.access != BoundaryAccess::Implementation {
            return Ok(());
        }
        let binding = session_binding(config);
        super::super::session_bridge::expire_retry_for_session(config_path, &binding).map_err(
            |error| format!("Could not expire the application-owned focused retry: {error}"),
        )
    };
    let Some(command) = arguments["command"]
        .as_str()
        .filter(|value| !value.trim().is_empty() && value.len() <= 65_536)
    else {
        let guidance =
            "A non-empty shell command up to 64 KiB is required; no command was executed.";
        return Err(with_expiry_diagnostic(guidance, expire_retry()));
    };
    if let Some(deferred) = command_deferral::defer(
        config.access,
        command,
        &config.confirmed_app_owned_gates,
        arguments.get("full_suite_diagnostic"),
    ) {
        return Ok((with_expiry_diagnostic(&deferred, expire_retry()), true));
    }
    let timeout = arguments["timeout_seconds"].as_u64().unwrap_or(300).clamp(
        1,
        crate::harness::execution_security::MAX_COMMAND_TIMEOUT_SECONDS,
    );
    let binding = session_binding(config);
    let output = super::super::session_bridge::call_with_strategy(
        config_path,
        &binding,
        command,
        timeout,
        arguments["diagnostic_strategy"].as_str(),
    )
    .map_err(|error| diagnose_session_error(error, timeout))?;
    let mut text = output.stdout;
    if !output.stderr.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&output.stderr);
    }
    if let Some(code) = output.exit_code {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&format!("Exit code: {code}"));
    }
    Ok((text, output.is_error))
}

fn session_binding(config: &ServerConfig) -> super::super::session_bridge::SessionBinding {
    super::super::session_bridge::SessionBinding {
        session_id: config.session_id.clone(),
        capability_id: config.capability_id.clone(),
        target_id: config.target_id.clone().unwrap_or_else(|| "local".into()),
        target_arch: config.target_arch.clone(),
        task_id: config.task_id.clone(),
        workspace_id: config.workspace_id.clone(),
        access: match config.access {
            BoundaryAccess::ReadOnly => "read_only".into(),
            BoundaryAccess::InvestigationBroker => "investigation_broker".into(),
            BoundaryAccess::Implementation => "implementation".into(),
            BoundaryAccess::RuntimeQaScreenshotReview => "runtime_qa_screenshot_review".into(),
            BoundaryAccess::ComputerUseOnly => "computer_use_only".into(),
        },
    }
}

#[cfg(test)]
mod tests;
