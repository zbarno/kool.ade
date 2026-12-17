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
        bash["inputSchema"]["properties"]
            .get("full_suite_diagnostic")
            .is_some()
    );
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
        "Resolve the specific reported failed check first",
        "For a formatting-only correction, apply the reported formatting, then run standalone `cargo +1.98.1 fmt --all --check` first",
        "Do not rerun successful checks with unchanged inputs",
        "Before expensive verification, compare prior reports with the assignment and source",
        "implement outstanding feasible in-scope production paths first",
        "Finish related edits and format changed Rust sources within the permitted task scope before the first expensive compilation",
        "Select one inclusive focused test filter covering all related cases instead of running a narrow filter followed by a broader series",
        "Continue in the same call until all feasible assigned criteria are implemented and verified or a concrete blocker applies",
        "one passing test is not a reason to stop or report machine_repair",
        "For focused Rust work, use one inclusive relevant test filter covering all related cases",
        "avoid a separate check when that test builds affected targets unless instructions or coverage require it",
        "cargo check --locked --offline --tests",
        "cargo test --locked --offline --lib <filter>",
        "before the first offline build or test in a fresh or resumed session without prepared dependency evidence",
        "cargo fetch --locked --offline",
        "using the current lock identity",
        "`test -w PATH` exit 0 means the shell reports PATH writable; nonzero means it does not",
        "not the outer host sandbox or Git metadata",
        "Assess source writability only for assigned source paths through koolade_bash",
        "Git metadata remains read-only",
        "canonical app-owned full Rust suite command is deferred",
        "Deferred commands do not execute and produce no test result",
        "Before first compilation and again before final handoff, reconcile every current application-validated direction, including required fixture and test corrections",
        "These current directions take priority over historical stop narratives; preserve genuine hard stops and task scope",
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
        "not test passes",
        "Exact standalone commands",
        "cargo check --locked --offline --tests",
        "cargo test --locked --offline --lib <filter>",
        "each separately in its own koolade_bash call",
        "before the first offline build or test in a fresh or resumed session without prepared dependency evidence",
        "using the current lock identity",
        "Resolve the specific reported failed check first",
        "run standalone `cargo +1.98.1 fmt --all --check` first",
        "Do not rerun successful checks with unchanged inputs",
    ] {
        assert!(
            description.contains(guidance),
            "missing guidance: {guidance}"
        );
    }
}

#[test]
fn implementation_bash_defers_canonical_full_suite_without_claiming_a_result() {
    let mut config = config(BoundaryAccess::Implementation);
    config.confirmed_app_owned_gates =
        vec![crate::harness::AppOwnedFullSuiteGate::NextestLockedAllTargets];
    let response = call(
        Path::new("/tmp/mcp/absent-server.json"),
        &config,
        "koolade_bash",
        &json!({
            "command": "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast"
        }),
    );
    assert_eq!(response["isError"], true);
    let text = response["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("was not executed"));
    assert!(text.contains("not a test result"));
    assert!(text.contains("Run a focused test"));
}

#[test]
fn response_timeout_is_reported_as_unknown_outcome_not_docker_unavailability() {
    let diagnostic = diagnose_session_error(
        anyhow::Error::new(
            crate::harness::execution_security::SessionResponseReadTimeout(std::io::Error::from(
                std::io::ErrorKind::TimedOut,
            )),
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
        confirmed_app_owned_gates: Vec::new(),
    }
}
