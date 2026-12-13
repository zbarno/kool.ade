use super::*;
use std::{io::BufRead, os::unix::net::UnixListener};

fn fixture_snapshot() -> crate::harness::resource_bridge::CacheSnapshot {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("cache.bin"), b"synthetic cache").unwrap();
    crate::harness::resource_bridge::CacheSnapshot::capture(
        root.path(),
        "33333333-3333-4333-8333-333333333333",
        crate::execution::contract::DependencyCacheEcosystemV1::Cargo,
        "44444444-4444-4444-8444-444444444444",
        "sha256:synthetic-lock",
        "x86_64",
        "local",
    )
    .unwrap()
}

fn fixture_binding() -> SessionBinding {
    SessionBinding {
        session_id: "11111111-1111-4111-8111-111111111111".into(),
        capability_id: "22222222-2222-4222-8222-222222222222".into(),
        task_id: "33333333-3333-4333-8333-333333333333".into(),
        workspace_id: "44444444-4444-4444-8444-444444444444:33333333-3333-4333-8333-333333333333:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
        access: "implementation".into(),
        target_id: "local".into(),
        target_arch: Some("x86_64".into()),
    }
}

#[cfg(unix)]
#[test]
fn production_stage_cache_transfers_namespaced_id_and_rejects_malformed_id() {
    // Production boundary: calls stage_cache and observes its real Unix-socket request.
    // A validator unit test cannot prove the accepted ID reaches transport. The fake
    // transport returns a success response; no Docker, SSH, provider, or broker is used.
    // Setup cost is low (temporary directory, archive capture, and local socket).
    let scratch = tempfile::Builder::new()
        .prefix("k-")
        .tempdir_in(std::env::temp_dir())
        .unwrap();
    let config_path = scratch.path().join("server.json");
    let socket_path = scratch.path().join("e.sock");
    let listener = UnixListener::bind(&socket_path).unwrap();
    let binding = fixture_binding();
    let snapshot = fixture_snapshot();
    let archive_len = snapshot.archive.len();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
        let mut line = Vec::new();
        reader.read_until(b'\n', &mut line).unwrap();
        let request: CacheStageRequest = serde_json::from_slice(&line).unwrap();
        assert_eq!(
            request.dependency_request_id,
            "dependency-55555555-5555-4555-8555-555555555555"
        );
        let mut archive = vec![0; request.archive_bytes];
        reader.read_exact(&mut archive).unwrap();
        assert_eq!(archive.len(), archive_len);
        serde_json::to_writer(
            &mut stream,
            &ToolResponse {
                stdout: "ok".into(),
                stderr: String::new(),
                exit_code: Some(0),
                is_error: false,
            },
        )
        .unwrap();
        stream.write_all(b"\n").unwrap();
    });

    stage_cache(
        &config_path,
        &binding,
        "dependency-55555555-5555-4555-8555-555555555555",
        snapshot,
    )
    .unwrap();
    server.join().unwrap();

    let error = stage_cache(
        &scratch.path().join("missing.json"),
        &binding,
        "dependency-not-a-uuid",
        fixture_snapshot(),
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("dependency request ID is invalid")
    );
}
