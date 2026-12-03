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
