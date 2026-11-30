use std::{path::Path, process::Command, time::Duration};

use sha2::{Digest, Sha256};

use super::*;
use crate::runtime_qa::{QaPlatform, desktop_git_fixture::PRIVATE_CHECKOUT};

// The receipt-verified artifact is streamed into the same rootless driver
// tmpfs used in production, then materialized as the unprivileged runtime
// identity. A unit test cannot exercise Docker's mounts or Git clone there.
// Requires Git and a rootless Docker CLI with the Desktop QA image loaded.
// Setup is one synthetic commit and two short idle containers.
#[tokio::test]
#[ignore = "requires rootless Docker and the loaded desktop QA candidate"]
async fn rootless_desktop_stages_the_approved_git_bundle_before_launch() {
    let docker = bollard::Docker::connect_with_local_defaults().unwrap();
    let info = docker.info().await.unwrap();
    assert!(
        info.security_options
            .unwrap_or_default()
            .iter()
            .any(|option| option.contains("name=rootless"))
    );
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let artifacts = root.path().join("artifacts");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&artifacts).unwrap();
    git(&source, &["init", "-q", "--initial-branch=main"]);
    let spec = b"# Synthetic spec\n\nOnly the approved bytes may be staged.\n";
    std::fs::write(source.join("spec.md"), spec).unwrap();
    git(&source, &["add", "spec.md"]);
    git(
        &source,
        &[
            "-c",
            "user.email=qa@example.invalid",
            "-c",
            "user.name=QA Fixture",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "-qm",
            "Freeze synthetic spec",
        ],
    );
    let pin = git(&source, &["rev-parse", "HEAD"]);
    let bundle = artifacts.join("fixture.bundle");
    git(
        &source,
        &[
            "bundle",
            "create",
            bundle.to_str().unwrap(),
            "refs/heads/main",
        ],
    );
    let reference = "git-bundle-v1:fixture.bundle";
    let paths = vec!["fixture.bundle".to_owned()];
    let hashes = [(
        paths[0].clone(),
        format!("{:x}", Sha256::digest(std::fs::read(&bundle).unwrap())),
    )]
    .into();
    let (upload, _) = snapshot_selected_files(&artifacts, &paths, &hashes, 1024 * 1024).unwrap();
    let mounts = [QaArtifactMount::inspect(&artifacts, "/workspace").unwrap()];
    let lock = candidate_desktop_lock();
    let image = lock.select(RuntimeProfile::DesktopQa, "amd64").unwrap();
    let mut request = request();
    request.schema_version = 2;
    request.relevant_platforms = vec![QaPlatform::LinuxDesktop];
    request.runtime_image_profile = Some(RuntimeProfile::DesktopQa);
    request.runtime_image_digest = Some(image.digest.clone());
    request.test_data_fixture_ref = Some(reference.into());
    request.verify_desktop_git_bundle_artifact(&paths).unwrap();
    let spec_inputs = QaDriverContainerSpec {
        owner_id: &request.execution_session_id,
        request: &request,
        task_uid: &request.parent_task_uid,
        driver: "desktop",
        image: &image,
        artifacts: &mounts,
        dependency_caches: &[],
        network: QaDriverNetwork::Disabled,
        service_lease: None,
        relay_binding: None,
        resources: &resources(),
    };
    let name = format!("koolade-qa-{}", request.qa_run_id);
    let (_sender, mut cancel) = tokio::sync::watch::channel(false);
    let container = create_driver_container_with_fixture(
        &docker,
        &name,
        spec_inputs.create_body_with_lock(&lock).unwrap(),
        std::slice::from_ref(&upload),
        Duration::from_secs(30),
        1024,
        request.desktop_git_bundle_path().unwrap(),
        &mut cancel,
    )
    .await
    .unwrap();
    let checkout_pin = Command::new("docker")
        .args([
            "exec",
            &container,
            "git",
            "-C",
            PRIVATE_CHECKOUT,
            "rev-parse",
            "HEAD",
        ])
        .output();
    let checkout_spec = Command::new("docker")
        .args([
            "exec",
            &container,
            "git",
            "-C",
            PRIVATE_CHECKOUT,
            "show",
            "HEAD:spec.md",
        ])
        .output();
    cleanup_driver_container(&docker, &container).await.unwrap();
    let checkout_pin = checkout_pin.unwrap();
    let checkout_spec = checkout_spec.unwrap();
    assert!(checkout_pin.status.success() && checkout_spec.status.success());
    assert_eq!(checkout_pin.stdout, pin);
    assert_eq!(checkout_spec.stdout, spec);

    let result = create_driver_container_with_fixture(
        &docker,
        &name,
        spec_inputs.create_body_with_lock(&lock).unwrap(),
        &[upload],
        Duration::from_secs(30),
        1024,
        Some("missing.bundle"),
        &mut cancel,
    )
    .await;
    assert!(result.unwrap_err().message.contains("approved Git bundle"));
    assert!(matches!(
        docker.inspect_container(&name, None).await,
        Err(bollard::errors::Error::DockerResponseServerError {
            status_code: 404,
            ..
        })
    ));
}

fn git(root: &Path, args: &[&str]) -> Vec<u8> {
    let result = Command::new("git")
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    result.stdout
}
