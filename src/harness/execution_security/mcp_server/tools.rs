use super::{BoundaryAccess, ServerConfig, resource};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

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
                "Run a shell command in the assigned task clone inside Kool.ad/e's Docker implementation session. timeout_seconds defaults to 300 seconds (maximum {}); Docker setup, command execution, and output collection all consume this budget. Omit it for short probes; batch related read-only inspections and give long checks adequate time. On task start or resume, first read the current task instructions and inspect preserved workspace changes; use `rg` for searches, with `grep` as a fallback if `rg` is unavailable. Implement known outstanding changes before expensive builds or checks unless reproducing or diagnosing an actual failure or an explicit task requirement calls for a baseline. Do not rerun successful checks on unchanged inputs merely because work resumed or dependencies were restored. After edits, verify changed work. Run each locked offline check or focused test as the only command in its own koolade_bash call on every retry; include no edits, formatting, wrappers, or other commands. Only standalone exact commands qualify for configured build resources. If the response times out, the command outcome may be unknown: inspect state before retrying and never blindly replay writes. Network and host credentials are unavailable.",
                crate::harness::execution_security::MAX_COMMAND_TIMEOUT_SECONDS
            ),
            BoundaryAccess::RuntimeQaScreenshotReview => "Screenshot inspection is the only tool available in this runtime QA reviewer session.".to_owned(),
            BoundaryAccess::ComputerUseOnly => "Computer Use tools are available for this task.".to_owned(),
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "command": { "type": "string", "description": "The shell command to run inside the Docker execution session." },
                "timeout_seconds": { "type": "integer", "minimum": 1, "maximum": crate::harness::execution_security::MAX_COMMAND_TIMEOUT_SECONDS, "description": "Total seconds for Docker setup, command execution, and output collection; defaults to 300. Omit for short probes. Batch related inspections; allow adequate time for long checks." },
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
                "description": "Submit a package need to Kool.ad/e Man.ager. For missing Rust locked dependencies, request cargo existing_restore with `cargo fetch --locked --offline` to prepare dependencies. Read current task instructions and preserved changes first, then implement known outstanding changes before expensive checks unless reproducing or diagnosing an actual failure or an explicit task requirement calls for a baseline. Do not rerun successful checks on unchanged inputs merely because work resumed or dependencies were restored. After edits, verify changed work; fetch and check commands prepare or compile code and are not test passes. Run required scoped `cargo check --locked --offline --tests` and, when appropriate, focused `cargo test --locked --offline --lib <filter>` separately. Continue code editing while dependency checks are pending; report outstanding verification honestly if packages remain unavailable. The application owns task identity and authorization; this tool cannot grant access or change sandbox permissions.",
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
    let Some(command) = arguments["command"]
        .as_str()
        .filter(|value| !value.trim().is_empty() && value.len() <= 65_536)
    else {
        return Err("A non-empty shell command up to 64 KiB is required".into());
    };
    let timeout = arguments["timeout_seconds"].as_u64().unwrap_or(300).clamp(
        1,
        crate::harness::execution_security::MAX_COMMAND_TIMEOUT_SECONDS,
    );
    let binding = super::super::session_bridge::SessionBinding {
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
    };
    let output = super::super::session_bridge::call(config_path, &binding, command, timeout)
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

fn diagnose_session_error(error: anyhow::Error, timeout: u64) -> String {
    if error
        .downcast_ref::<super::super::SessionResponseReadTimeout>()
        .is_some()
    {
        format!(
            "Docker command response timed out after the {timeout}s command budget plus {}s bridge response grace. The command may have completed, so its outcome is unknown; inspect the task clone and command effects before deciding whether to retry. Never blindly replay a write. This timeout does not establish that Docker is unavailable.",
            crate::harness::execution_security::BRIDGE_RESPONSE_GRACE_SECONDS
        )
    } else {
        format!("Docker execution session is unavailable: {error:#}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn planner_binding() -> crate::artifacts::reference_selection::PlannerReferenceBinding {
        crate::artifacts::reference_selection::PlannerReferenceBinding {
            project_id: uuid::Uuid::nil(),
            workspace_id: "project:task:source".into(),
            task_id: "task".into(),
            feature_uid: "feature-uid".into(),
            feature_id: "feature".into(),
            spec_revision: "spec".into(),
            plan_revision: Some("plan".into()),
        }
    }

    #[test]
    fn read_only_mode_only_exposes_the_sandboxed_shell_tool() {
        let config = config(BoundaryAccess::ReadOnly);
        let listed = list(&config);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["name"], "koolade_bash");
        let unavailable = call(
            Path::new("/tmp/mcp/server.json"),
            &config,
            "koolade_resource",
            &Value::Null,
        );
        assert_eq!(unavailable["isError"], true);
    }

    #[test]
    fn planner_reference_tool_is_registered_only_when_attached_to_authorized_routes() {
        let mut config = config(BoundaryAccess::ReadOnly);
        assert_eq!(list(&config).len(), 1);
        config.planner_reference = Some(super::super::PlannerReferenceAccessV1 {
            binding: planner_binding(),
            sha256: "a".repeat(64),
            total_bytes: 12,
        });
        let listed = list(&config);
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[1]["name"], "koolade_planner_reference");
        assert_eq!(listed[1]["inputSchema"]["additionalProperties"], false);
        assert_eq!(listed[1]["inputSchema"]["required"], json!(["offset"]));
        config.access = BoundaryAccess::Implementation;
        let implementation_tools = list(&config);
        assert!(
            implementation_tools
                .iter()
                .any(|tool| tool["name"] == "koolade_planner_reference")
        );
        assert!(
            implementation_tools
                .iter()
                .any(|tool| tool["name"] == "koolade_bash")
        );
        config.planner_reference = None;
        assert!(
            list(&config)
                .iter()
                .all(|tool| tool["name"] != "koolade_planner_reference")
        );
    }

    #[cfg(unix)]
    #[test]
    fn bounded_planner_tool_retrieves_private_chunk_through_the_session_bridge() {
        use std::{
            io::{BufRead, BufReader, Write},
            os::unix::net::UnixListener,
        };
        let directory = tempfile::tempdir().unwrap();
        let listener = UnixListener::bind(directory.path().join("e.sock")).unwrap();
        let mut config = config(BoundaryAccess::Implementation);
        config.planner_reference = Some(super::super::PlannerReferenceAccessV1 {
            binding: planner_binding(),
            sha256: "b".repeat(64),
            total_bytes: 15,
        });
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["access"], "implementation");
            assert!(request.get("path").is_none());
            serde_json::to_writer(
                &mut stream,
                &json!({
                "sha256": "b".repeat(64), "offset": 0, "next_offset": 15,
                "total_bytes": 15, "text": "private excerpt", "complete": true
                }),
            )
            .unwrap();
            stream.write_all(b"\n").unwrap();
        });
        let response = call(
            &directory.path().join("server.json"),
            &config,
            "koolade_planner_reference",
            &json!({"offset": 0}),
        );
        server.join().unwrap();
        assert_eq!(response["isError"], false);
        assert!(
            response["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("private excerpt")
        );
    }

    #[test]
    fn manager_investigation_mode_never_exposes_shell_or_other_tools() {
        let mut config = config(BoundaryAccess::InvestigationBroker);
        let id = "00000000-0000-4000-8000-000000000002".to_owned();
        config.investigation_authorization = Some(crate::core::investigation_broker::InvestigationAuthorizationV1 {
            code_root: PathBuf::from("/synthetic/repo"),
            planning_root: PathBuf::from("/synthetic/planning"),
            receipt_root: PathBuf::from("/synthetic/receipts"),
            project_id: "00000000-0000-4000-8000-000000000003".into(),
            repository_id: "root".into(),
            source_ref: "refs/heads/main".into(),
            source_sha: "a".repeat(40),
            workspace_id: format!("00000000-0000-4000-8000-000000000003:{id}:{}", "a".repeat(40)),
            task_id: id,
            cancellation_id: "00000000-0000-4000-8000-000000000002".into(),
            task_revision: "planning-revision-1".into(),
            profile: serde_json::from_value(serde_json::json!({
                "schema_version": 1, "key": {"repository_id":"root", "source_ref":"refs/heads/main", "commit_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "dirty_checkout":false},
                "scanned_at_unix_ms":1, "status":"unavailable", "languages":[], "manifests":[], "build_and_test_conventions":[],
                "top_level_subsystems":[], "entry_points_and_interfaces":[], "dependencies":[], "execution_boundaries":[], "observed_capabilities":[],
                "navigation_candidates":[], "omissions":[], "scan":{"tree_entries_seen":0,"files_read":0,"bytes_read":0,"navigation_indexes_read":0,"documents_read":0,"truncated":false}
            })).unwrap(),
            repositories: crate::core::project_repos::ProjectManifest { repositories: vec![crate::core::project_repos::Repository { id: "root".into(), role: "Primary code".into(), remote: String::new(), display_name: None }] },
            approved_comparison_revisions: Vec::new(),
        });
        let listed = list(&config);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["name"], "koolade_investigate");
        let response = call(
            Path::new("/tmp/server.json"),
            &config,
            "koolade_bash",
            &Value::Null,
        );
        assert_eq!(response["isError"], true);
    }

    #[test]
    fn implementation_tools_are_exactly_the_shared_policy_surface() {
        let config = config(BoundaryAccess::Implementation);
        let listed = list(&config);
        let names = listed
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            ["koolade_bash", "koolade_resource", "koolade_dependency"]
        );
        let bash = &listed[0];
        assert!(
            bash["description"]
                .as_str()
                .unwrap()
                .contains("defaults to 300 seconds")
        );
        assert!(
            bash["description"]
                .as_str()
                .unwrap()
                .contains("output collection")
        );
        assert!(
            bash["description"]
                .as_str()
                .unwrap()
                .contains("never blindly replay writes")
        );
        for guidance in [
            "batch related read-only inspections",
            "only command in its own koolade_bash call on every retry",
            "no edits, formatting, wrappers, or other commands",
            "Only standalone exact commands qualify for configured build resources",
            "On task start or resume, first read the current task instructions and inspect preserved workspace changes",
            "with `grep` as a fallback if `rg` is unavailable",
            "Implement known outstanding changes before expensive builds or checks",
            "unless reproducing or diagnosing an actual failure or an explicit task requirement calls for a baseline",
            "Do not rerun successful checks on unchanged inputs merely because work resumed or dependencies were restored",
            "After edits, verify changed work",
        ] {
            assert!(
                bash["description"].as_str().unwrap().contains(guidance),
                "missing tool guidance: {guidance}"
            );
        }
        assert!(
            bash["inputSchema"]["properties"]["timeout_seconds"]["description"]
                .as_str()
                .unwrap()
                .contains("defaults to 300")
        );
        let dependency = &listed[2];
        let description = dependency["description"].as_str().unwrap();
        for guidance in [
            "cargo fetch --locked --offline",
            "cargo check --locked --offline --tests",
            "cargo test --locked --offline --lib <filter>",
            "not test passes",
            "separately",
            "implement known outstanding changes before expensive checks",
            "unless reproducing or diagnosing an actual failure or an explicit task requirement calls for a baseline",
            "Do not rerun successful checks on unchanged inputs merely because work resumed or dependencies were restored",
            "After edits, verify changed work",
        ] {
            assert!(
                description.contains(guidance),
                "missing guidance: {guidance}"
            );
        }
    }

    #[test]
    fn response_timeout_is_reported_as_unknown_outcome_not_docker_unavailability() {
        let diagnostic = diagnose_session_error(
            anyhow::Error::new(
                crate::harness::execution_security::SessionResponseReadTimeout(
                    std::io::Error::from(std::io::ErrorKind::TimedOut),
                ),
            ),
            300,
        );
        assert!(diagnostic.contains("outcome is unknown"));
        assert!(diagnostic.contains("Never blindly replay a write"));
        assert!(!diagnostic.contains("Docker execution session is unavailable"));
    }

    #[test]
    fn connect_or_write_timeout_is_not_reported_as_a_response_timeout() {
        let diagnostic = diagnose_session_error(
            anyhow::Error::from(std::io::Error::from(std::io::ErrorKind::TimedOut)),
            300,
        );
        assert!(diagnostic.contains("Docker execution session is unavailable"));
        assert!(!diagnostic.contains("outcome is unknown"));
    }

    fn config(access: BoundaryAccess) -> ServerConfig {
        ServerConfig {
            protocol_version: 2,
            access,
            session_id: "00000000-0000-4000-8000-000000000001".into(),
            task_id: "00000000-0000-4000-8000-000000000002".into(),
            workspace_id: format!(
                "00000000-0000-4000-8000-000000000003:00000000-0000-4000-8000-000000000002:{}",
                "a".repeat(40)
            ),
            capability_id: "00000000-0000-4000-8000-000000000004".into(),
            target_id: Some("local".into()),
            target_arch: Some("amd64".into()),
            resource_socket: None,
            resource_cache: None,
            screenshot_access: None,
            investigation_authorization: None,
            computer_use: None,
            planner_reference: None,
        }
    }
}
