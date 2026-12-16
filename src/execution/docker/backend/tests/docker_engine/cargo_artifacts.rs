use std::{fs, time::Instant};

use crate::execution::{
    backend::ExecutionBackend,
    contract::{EventPageRequestV1, ExecutionModeV1, WorkspaceRef},
    docker::images::{ImageLock, RuntimeProfile},
    policy::ExecutionPolicyV1,
};

use super::support::{
    Fixture, OPT_IN, backend, container_cleanup, native_docker_arch, now_unix_ms,
    prepare_and_start, request, workspace,
};

const DEPENDENCIES: usize = 128;
pub(super) const MAX_DIAGNOSTIC_BYTES: usize = 8 * 1024;
const IMPLEMENTATION: &str = "cargo test --locked --offline --lib focused_cache_fixture";
const VERIFICATION: &str = "cargo +1.98.1 test --locked --doc";

/// Production boundary: bounded Cargo requests -> rootless Docker tmpfs targets -> private
/// artifact storage -> restored outputs consumed by Cargo. Covers cold/warm artifact reuse for
/// Implementation and the canonical Verification doc-test command, plus same-size stale-source
/// rejection. Unit tests cannot prove archive staging, Cargo/rustdoc consumption, and execution
/// policy together. Requires opt-in, native Linux amd64, rootless Docker, and the locked Rust image
/// locally available or pullable; high setup cost is a synthetic 128-crate offline graph and five
/// bounded executions.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repeated_focused_cargo_test_reuses_private_compiled_artifacts() {
    if std::env::var(OPT_IN).ok().as_deref() != Some("1") {
        eprintln!("skipping Cargo artifact integration; set {OPT_IN}=1 to opt in");
        return;
    }
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        eprintln!("skipping Cargo artifact integration; requires native Linux amd64");
        return;
    }

    let fixture = Fixture::new();
    let mut task = workspace();
    let clone = fixture.task_clone(&task);
    write_fixture(&clone);
    task.source_sha = Fixture::commit_task_clone(&clone);
    let (engine, clone) = backend(&fixture, task.clone());
    let info = engine.docker.info().await.expect("Docker Engine info");
    assert!(
        info.security_options
            .unwrap_or_default()
            .iter()
            .any(|option| option.contains("name=rootless")),
        "Cargo artifact integration must use rootless Docker"
    );
    let implementation_cold = run_cargo(
        &engine,
        &task,
        IMPLEMENTATION,
        ExecutionModeV1::Implementation,
        1,
        Expected::ColdPass,
    )
    .await;
    let implementation_warm = run_cargo(
        &engine,
        &task,
        IMPLEMENTATION,
        ExecutionModeV1::Implementation,
        2,
        Expected::WarmPass,
    )
    .await;
    let verification_cold = run_cargo(
        &engine,
        &task,
        VERIFICATION,
        ExecutionModeV1::Verification,
        3,
        Expected::ColdDocPass,
    )
    .await;
    let verification_warm = run_cargo(
        &engine,
        &task,
        VERIFICATION,
        ExecutionModeV1::Verification,
        4,
        Expected::WarmDocPass,
    )
    .await;
    eprintln!(
        "Cargo artifact timings including workspace preparation: implementation cold={}ms warm={}ms; Verification doc cold={}ms warm={}ms; dependencies={DEPENDENCIES}",
        implementation_cold.as_millis(),
        implementation_warm.as_millis(),
        verification_cold.as_millis(),
        verification_warm.as_millis(),
    );

    fs::write(clone.join("src/lib.rs"), doc_fixture(true)).unwrap();
    run_cargo(
        &engine,
        &task,
        IMPLEMENTATION,
        ExecutionModeV1::Implementation,
        5,
        Expected::ChangedFailure,
    )
    .await;
}

fn write_fixture(clone: &std::path::Path) {
    fs::create_dir_all(clone.join("src")).unwrap();
    fs::create_dir_all(clone.join("crates")).unwrap();
    let mut manifest = String::from(
        "[package]\nname = \"cargo-cache-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\nmembers = [\".\"]\nexclude = [\"crates/*\"]\n\n[dependencies]\n",
    );
    let mut lock = String::from(
        "version = 4\n\n[[package]]\nname = \"cargo-cache-fixture\"\nversion = \"0.1.0\"\ndependencies = [\n",
    );
    for index in 0..DEPENDENCIES {
        let name = format!("cache-dep-{index:03}");
        let directory = clone.join("crates").join(&name);
        fs::create_dir_all(directory.join("src")).unwrap();
        fs::write(
            directory.join("Cargo.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        )
        .unwrap();
        fs::write(
            directory.join("src/lib.rs"),
            format!("pub fn value() -> usize {{ {index} }}\n"),
        )
        .unwrap();
        manifest.push_str(&format!("{name} = {{ path = \"crates/{name}\" }}\n"));
        lock.push_str(&format!("    \"{name}\",\n"));
    }
    lock.push_str("]\n");
    for index in 0..DEPENDENCIES {
        lock.push_str(&format!(
            "\n[[package]]\nname = \"cache-dep-{index:03}\"\nversion = \"0.1.0\"\n"
        ));
    }
    fs::write(clone.join("Cargo.toml"), manifest).unwrap();
    fs::write(clone.join("Cargo.lock"), lock).unwrap();
    fs::write(clone.join("src/lib.rs"), doc_fixture(false)).unwrap();
}

fn doc_fixture(fail: bool) -> String {
    let sum = (0..DEPENDENCIES)
        .map(|index| format!("cache_dep_{index:03}::value()"))
        .collect::<Vec<_>>()
        .join(" + ");
    let expected = if fail { "5" } else { "4" };
    format!(
        "//! ```\n//! assert_eq!({sum}, 8128);\n//! ```\n\n#[cfg(test)]\nmod tests {{\n    #[test]\n    fn focused_cache_fixture() {{ assert_eq!(2 + 2, {expected}); }}\n}}\n"
    )
}

#[derive(Clone, Copy)]
enum Expected {
    ColdPass,
    WarmPass,
    ColdDocPass,
    WarmDocPass,
    ChangedFailure,
}

async fn run_cargo(
    engine: &crate::execution::docker::backend::DockerExecutionBackend,
    workspace: &WorkspaceRef,
    command: &str,
    mode: ExecutionModeV1,
    sequence: u64,
    expected: Expected,
) -> std::time::Duration {
    // request() supplies fresh execution and authorization identities on every generation.
    let mut run = request(workspace.clone(), command);
    run.image_digest = ImageLock::bundled()
        .expect("bundled image lock")
        .select(RuntimeProfile::Rust, native_docker_arch())
        .expect("locked Rust image for native architecture")
        .digest;
    run.resource_budget.memory_bytes = 4 * 1024 * 1024 * 1024;
    run.resource_budget.temporary_disk_bytes = 4 * 1024 * 1024 * 1024;
    run.deadline_unix_ms = now_unix_ms() + 300_000;
    run.mode = mode;
    run.request_sequence = sequence;
    run.policy = ExecutionPolicyV1::for_mode(mode, run.resource_budget.clone(), Default::default())
        .expect("mode execution policy");
    run.policy = run.policy.without_scoped_workspace_write();
    let _cleanup = container_cleanup(&run);
    let started = Instant::now();
    let (_lease, handle) = prepare_and_start(engine, &run).await;
    engine.exec(&handle, &run).await.expect("Cargo command");
    let result = engine
        .collect_artifacts(&handle)
        .await
        .expect("collect Cargo artifacts");
    let elapsed = started.elapsed();
    let (exit, compiled, expected_output) = match expected {
        Expected::ColdPass | Expected::ColdDocPass => (0, true, "1 passed"),
        Expected::WarmPass | Expected::WarmDocPass => (0, false, "1 passed"),
        Expected::ChangedFailure => (101, true, "left: 4"),
    };
    let events = engine
        .events(&handle, EventPageRequestV1::new(0, 256).unwrap())
        .await
        .unwrap();
    let output = events
        .iter()
        .filter_map(|event| match &event.event {
            crate::execution::contract::ExecutionEventKindV1::Stdout { chunk }
            | crate::execution::contract::ExecutionEventKindV1::Stderr { chunk } => {
                Some(chunk.as_str())
            }
            _ => None,
        })
        .collect::<String>();
    let diagnostic = bounded_synthetic_output(&output, MAX_DIAGNOSTIC_BYTES);
    assert_eq!(
        result.exit_code,
        Some(exit),
        "Cargo fixture command failed: expected exit {exit}, got {:?}; workspace prepared before execution; image={}, mode={mode:?}, sequence={sequence}, command={command:?}; bounded synthetic output:\n{diagnostic}",
        result.exit_code,
        run.image_digest,
    );
    assert!(
        output.contains(expected_output),
        "expected command output {expected_output:?}; bounded synthetic output:\n{diagnostic}"
    );
    let compiles = output
        .lines()
        .filter(|line| line.contains("Compiling "))
        .count();
    assert_eq!(
        compiles > 0,
        compiled,
        "unexpected Cargo compilation output; bounded synthetic output:\n{diagnostic}"
    );
    engine.release(&handle).await.unwrap();
    elapsed
}

pub(super) fn bounded_synthetic_output(output: &str, max_bytes: usize) -> String {
    let sanitized = output
        .replace(std::env::temp_dir().to_string_lossy().as_ref(), "<tmp>")
        .replace('\0', "�");
    if sanitized.len() <= max_bytes {
        return sanitized;
    }
    let marker = "\n<diagnostic middle truncated>\n";
    let side = (max_bytes.saturating_sub(marker.len())) / 2;
    let mut head_end = side.min(sanitized.len());
    while !sanitized.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let mut tail_start = sanitized.len().saturating_sub(side);
    while !sanitized.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    format!(
        "{}{marker}{}",
        &sanitized[..head_end],
        &sanitized[tail_start..]
    )
}

#[cfg(test)]
mod diagnostic_tests {
    #[test]
    fn fixture_diagnostics_are_bounded_and_hide_runner_temp_root() {
        let temp = std::env::temp_dir();
        let source = format!(
            "begin error under {}: {} end failure",
            temp.display(),
            "x".repeat(200)
        );
        let diagnostic = super::bounded_synthetic_output(&source, 64);
        assert!(diagnostic.len() <= 64);
        assert!(!diagnostic.contains(&temp.to_string_lossy().to_string()));
        assert!(diagnostic.starts_with("begin error"));
        assert!(diagnostic.ends_with("end failure"));
        assert!(diagnostic.contains("<diagnostic middle truncated>"));
    }
}
