use super::*;

fn request_and_image() -> (ExecutionRequestV1, SelectedImage) {
    use crate::execution::{
        contract::{ExecutionTarget, ResourceBudgetV1, WorkspaceRef},
        docker::images::{ImageLock, RuntimeProfile},
        policy::ExecutionPolicyV1,
    };
    use std::collections::BTreeSet;

    let image = ImageLock::bundled()
        .unwrap()
        .select(RuntimeProfile::Rust, "amd64")
        .unwrap();
    let budget = ResourceBudgetV1::default();
    let request = ExecutionRequestV1 {
        schema_version: 1,
        execution_id: "quality-tools-test".into(),
        project_id: "project-test".into(),
        task_id: "task-test".into(),
        target: ExecutionTarget::local(),
        controller_target_id: None,
        private_files_attached: false,
        workspace: WorkspaceRef {
            project_id: "project-test".into(),
            task_id: "task-test".into(),
            source_sha: "a".repeat(40),
        },
        destination_sha: None,
        mode: ExecutionModeV1::Implementation,
        image_digest: image.digest.clone(),
        authorization_generation: "authorization-test".into(),
        argv: vec!["sh".into()],
        working_directory_relative: ".".into(),
        stdin: None,
        environment_allowlist: BTreeSet::new(),
        resource_budget: budget.clone(),
        deadline_unix_ms: 1,
        allowed_service_ports: BTreeSet::new(),
        broker_capability_ids: BTreeSet::new(),
        dependency_cache_refs: Vec::new(),
        cancellation_generation: 1,
        request_sequence: 1,
        policy: ExecutionPolicyV1::for_mode(
            ExecutionModeV1::Implementation,
            budget,
            BTreeSet::new(),
        )
        .unwrap(),
    };
    (request, image)
}

#[test]
fn quality_tool_archive_uses_fixed_executable_regular_files() {
    let archive = archive_tools(b"rustfmt", b"cargo-fmt", b"cargo-nextest").unwrap();
    let mut archive = tar::Archive::new(archive.as_slice());
    let mut entry_count = 0;
    for entry in archive.entries().unwrap().map(Result::unwrap) {
        entry_count += 1;
        assert!(entry.header().entry_type().is_file());
        assert_eq!(entry.header().mode().unwrap(), 0o755);
        assert_eq!(entry.header().uid().unwrap(), 10001);
        assert_eq!(entry.header().gid().unwrap(), 10001);
        let name = entry.path().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("quality-tools/"));
        let mut bytes = Vec::new();
        let mut entry = entry;
        entry.read_to_end(&mut bytes).unwrap();
        match name.as_str() {
            "quality-tools/rustfmt.real" => assert_eq!(bytes, b"rustfmt"),
            "quality-tools/cargo-fmt" => assert_eq!(bytes, b"cargo-fmt"),
            "quality-tools/cargo-nextest" => assert_eq!(bytes, b"cargo-nextest"),
            "quality-tools/rustfmt" => assert!(bytes.starts_with(b"#!/bin/sh\n")),
            _ => panic!("unexpected staged tool archive path"),
        }
    }
    assert_eq!(entry_count, 4);
}

#[test]
fn rustfmt_wrapper_scopes_library_path_to_rustfmt() {
    let archive = archive_tools(b"rustfmt", b"cargo-fmt", b"cargo-nextest").unwrap();
    let mut archive = tar::Archive::new(archive.as_slice());
    let mut wrapper = archive
        .entries()
        .unwrap()
        .map(Result::unwrap)
        .find(|entry| {
            entry
                .path()
                .is_ok_and(|path| path == Path::new("quality-tools/rustfmt"))
        })
        .unwrap();
    let mut bytes = Vec::new();
    wrapper.read_to_end(&mut bytes).unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    assert!(text.contains("export LD_LIBRARY_PATH="));
    assert!(text.contains("exec /run/koolade-runtime-qa/quality-tools/rustfmt.real"));
}

#[test]
#[cfg(unix)]
fn pinned_tool_reader_rejects_hash_mismatch_and_symlink_files() {
    let root = tempfile::tempdir().unwrap();
    let tool = root.path().join("tool");
    fs::write(&tool, b"synthetic executable").unwrap();
    let hash = format!("{:x}", sha2::Sha256::digest(b"synthetic executable"));
    assert_eq!(
        read_pinned(root.path(), "tool", &hash).unwrap(),
        b"synthetic executable"
    );
    assert!(read_pinned(root.path(), "tool", "00").is_err());

    let target = root.path().join("target");
    fs::write(&target, b"synthetic executable").unwrap();
    fs::remove_file(&tool).unwrap();
    std::os::unix::fs::symlink(&target, &tool).unwrap();
    assert!(read_pinned(root.path(), "tool", &hash).is_err());
}

#[test]
fn quality_tool_opt_in_rejects_ineligible_mode_and_digest_without_reading_directory() {
    let (mut request, image) = request_and_image();
    request.mode = ExecutionModeV1::Verification;
    assert!(
        load_from_directory(&request, &image, Some(Path::new("relative")))
            .unwrap()
            .is_none()
    );

    let (request, mut image) = request_and_image();
    image.digest = format!("sha256:{}", "0".repeat(64));
    assert!(
        load_from_directory(&request, &image, Some(Path::new("relative")))
            .unwrap()
            .is_none()
    );
}

#[test]
fn quality_tool_opt_in_rejects_invalid_directory_and_returns_none_without_opt_in() {
    let (request, image) = request_and_image();
    assert!(
        load_from_directory(&request, &image, None)
            .unwrap()
            .is_none()
    );
    assert!(load_from_directory(&request, &image, Some(Path::new("relative"))).is_err());
    assert!(
        load_from_directory(
            &request,
            &image,
            Some(Path::new("/missing/koolade-quality-tools"))
        )
        .is_err()
    );
}
