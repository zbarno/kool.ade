#![cfg(target_os = "linux")]
use koolade::{core::executable_workflow::SourceFile, execution::workflow_compiler::compile};

/// Production compiler transport and image boundary. A parser test cannot
/// exercise Docker stdin closure, bounded output or process exit/cleanup.
/// Requires a local rootless daemon and the locked Python image (~45 MB
/// download if absent). Warm runs take seconds. No credentials or model calls.
#[test]
#[ignore = "requires rootless Docker and the locked Python image"]
fn production_workflow_compiler_accepts_fixture_and_rejects_unsupported_source() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let source = include_str!("fixtures/executable-workflow/planning.py");
        let graph = compile(SourceFile::Planning, source).await.unwrap();
        let actual: serde_json::Value = serde_json::from_str(&graph).unwrap();
        let expected: serde_json::Value =
            serde_json::from_str(include_str!("fixtures/executable-workflow/compiled.json"))
                .unwrap();
        assert_eq!(actual, expected);
        let bad = source.replace("workflow = w.build()", "import os\nworkflow = w.build()");
        let error = compile(SourceFile::Planning, &bad)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("unsupported statement"), "{error}");
    });
}

/// Exercise both Feature examples through the real isolated compiler and the
/// controller's typed phase checks. Capturing the compiler/source-map boundary
/// requires rootless Docker with the locked Python image. Warm runs take seconds.
#[test]
#[ignore = "requires rootless Docker and the locked Python image"]
fn feature_examples_match_the_controller_contract_fixtures() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        for (phase, source, expected) in [
            (
                SourceFile::Planning,
                include_str!("fixtures/executable-workflow/feature-planning.py"),
                include_str!("fixtures/executable-workflow/feature-planning.json"),
            ),
            (
                SourceFile::Implementation,
                include_str!("fixtures/executable-workflow/feature-implementation.py"),
                include_str!("fixtures/executable-workflow/feature-implementation.json"),
            ),
        ] {
            let graph = compile(phase, source).await.unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&graph).unwrap(),
                serde_json::from_str::<serde_json::Value>(expected).unwrap()
            );
        }
    });
}

/// Launch the native CLI against the actual locked rootless compiler. A unit
/// test cannot observe native dispatch, the process boundary, or the absence
/// of app state after exit. Requires Docker and the locked image, with a
/// warm setup cost of seconds. It leaves the paired legacy task untouched.
#[test]
#[ignore = "requires rootless Docker and the locked Python image"]
fn shadow_compile_returns_the_production_graph_without_starting_a_workflow() {
    use sha2::{Digest, Sha256};
    use std::{
        io::Write,
        process::{Command, Stdio},
    };

    let home = tempfile::tempdir().unwrap();
    let private_state = home.path().join("state");
    let source = include_str!("fixtures/executable-workflow/feature-planning.py");
    let mut command = Command::new(env!("CARGO_BIN_EXE_koolade"));
    let mut child = command
        .args(["workflow", "shadow-compile", "planning"])
        .current_dir(home.path())
        .env("KOOLADE_HOME", &private_state)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(source.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let receipt: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let expected: serde_json::Value = serde_json::from_str(include_str!(
        "fixtures/executable-workflow/feature-planning.json"
    ))
    .unwrap();
    assert_eq!(receipt["compiled_workflow"], expected);
    assert_eq!(
        receipt["source_sha256"],
        format!("{:x}", Sha256::digest(source))
    );
    let graph = koolade::core::executable_workflow::PlannedGraph::from_compiler(
        &serde_json::to_vec(&expected).unwrap(),
        &koolade::core::executable_workflow::WorkflowSource::new(SourceFile::Planning, source),
    )
    .unwrap();
    assert_eq!(receipt["graph_sha256"], graph.digest());
    assert!(!private_state.exists());
    assert_eq!(home.path().read_dir().unwrap().count(), 0);
}
