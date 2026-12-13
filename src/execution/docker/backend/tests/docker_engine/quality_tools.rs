use std::fs;

use crate::execution::{
    backend::ExecutionBackend,
    contract::{EventPageRequestV1, ExecutionEventKindV1, ExecutionModeV1},
};

use super::support::{
    Fixture, OPT_IN, backend, container_cleanup, container_id, prepare_and_start, request,
    workspace,
};

const TOOLS_OPT_IN: &str = "KOOLADE_RUST_QUALITY_TOOLS_DIR";
const RUST_IMAGE: &str = "sha256:c49256cbe5ea0188bc658a689500d70c41eb51f009a7a7be209caf60a944f3ec";

/// Production boundary: Implementation request -> local Docker Engine container -> operator-
/// staged Rust tools -> synchronized task clone. The invariant is that pinned tools run from the
/// staged directory without workspace caching and formatting results return to the host clone.
/// Unit tests cannot prove Docker stages the binaries, resolves cargo subcommands from PATH, or
/// syncs formatted bytes. Requires native Linux amd64 Docker and operator-provided pinned tools;
/// setup cost is one small crate and a few minutes for first image preparation.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn implementation_uses_staged_rust_quality_tools_and_syncs_formatted_source() {
    if std::env::var(OPT_IN).ok().as_deref() != Some("1")
        || std::env::var_os(TOOLS_OPT_IN).is_none()
    {
        eprintln!(
            "skipping staged Rust tools integration; set {OPT_IN}=1 and {TOOLS_OPT_IN} to run it"
        );
        return;
    }
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        panic!("staged Rust quality tools require native Linux amd64");
    }

    let fixture = Fixture::new();
    let task = workspace();
    let (engine, clone) = backend(&fixture, task.clone());
    let source = clone.join("src/lib.rs");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(
        clone.join("Cargo.toml"),
        "[package]\nname='quality-fixture'\nversion='0.1.0'\nedition='2021'\n",
    )
    .unwrap();
    fs::write(&source, "pub fn quality_tools_fixture( )->u8{1}\n").unwrap();

    let mut run = request(
        task,
        "set -eu\ncargo +1.98.1 fmt --all\ncargo +1.98.1 fmt --all --check\ncargo +1.98.1 nextest --version\n",
    );
    run.image_digest = RUST_IMAGE.into();
    run.resource_budget.temporary_disk_bytes = 512 * 1024 * 1024;
    run.deadline_unix_ms = super::support::now_unix_ms() + 240_000;
    run.policy = crate::execution::policy::ExecutionPolicyV1::for_mode(
        ExecutionModeV1::Implementation,
        run.resource_budget.clone(),
        Default::default(),
    )
    .expect("fixture implementation policy");
    let _cleanup = container_cleanup(&run);
    let (_lease, handle) = prepare_and_start(&engine, &run).await;
    let id = container_id(&engine, &handle);
    engine
        .exec(&handle, &run)
        .await
        .expect("run staged quality tools");
    let result = engine
        .collect_artifacts(&handle)
        .await
        .expect("collect formatted task clone");
    assert_eq!(result.exit_code, Some(0), "{result:?}");
    let events = engine
        .events(&handle, EventPageRequestV1::new(0, 256).unwrap())
        .await
        .expect("read quality tool command output");
    assert!(
        events.iter().any(|event| matches!(
            &event.event,
            ExecutionEventKindV1::Stdout { chunk } if chunk.contains("cargo-nextest 0.9.148")
        )),
        "nextest output must include cargo-nextest 0.9.148: {events:?}"
    );
    let expected = "pub fn quality_tools_fixture() -> u8 {\n    1\n}\n";
    assert_eq!(fs::read_to_string(source).unwrap(), expected);
    engine
        .release(&handle)
        .await
        .expect("remove integration container");
    assert!(
        matches!(
            engine
                .docker
                .inspect_container(
                    &id,
                    Some(
                        bollard::query_parameters::InspectContainerOptionsBuilder::default()
                            .size(false)
                            .build(),
                    ),
                )
                .await,
            Err(bollard::errors::Error::DockerResponseServerError {
                status_code: 404,
                ..
            })
        ),
        "release must remove the Docker container"
    );
}

/// Production boundary: Verification request -> local Docker Engine -> staged pinned
/// Rust tools -> result collection. The invariant is that ordinary check-only commands find the
/// staged tools while leaving source unchanged and tools outside the task clone. Unit tests cannot
/// prove rustup's toolchain-qualified cargo subcommand lookup inside the image. Requires native
/// Linux amd64 Docker and the operator-provided pinned tools; setup cost is the locked image plus
/// a few minutes for first startup.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn verification_uses_staged_rust_quality_tools_for_check_only_commands() {
    if std::env::var(OPT_IN).ok().as_deref() != Some("1")
        || std::env::var_os(TOOLS_OPT_IN).is_none()
    {
        eprintln!(
            "skipping staged Rust Verification tools integration; set {OPT_IN}=1 and {TOOLS_OPT_IN} to run it"
        );
        return;
    }
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        panic!("staged Rust quality tools require native Linux amd64");
    }

    let fixture = Fixture::new();
    let task = workspace();
    let (engine, clone) = backend(&fixture, task.clone());
    let info = engine
        .docker
        .info()
        .await
        .expect("Docker Engine must answer info before verification");
    assert!(
        info.security_options
            .unwrap_or_default()
            .iter()
            .any(|option| option.contains("name=rootless")),
        "verification must use an actual rootless Docker Engine"
    );
    let source = clone.join("src/lib.rs");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    let contents = "pub fn quality_tools_fixture() -> u8 {\n    1\n}\n";
    fs::write(
        clone.join("Cargo.toml"),
        "[package]\nname='quality-fixture'\nversion='0.1.0'\nedition='2021'\n",
    )
    .unwrap();
    fs::write(
        clone.join("Cargo.lock"),
        "version = 4\n\n[[package]]\nname = \"quality-fixture\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(&source, contents).unwrap();

    let tools_dir = std::env::var_os(TOOLS_OPT_IN).map(std::path::PathBuf::from);
    let clippy_pair_present = tools_dir.as_deref().is_some_and(|directory| {
        directory.join("cargo-clippy").is_file() && directory.join("clippy-driver").is_file()
    });
    let clippy_check = if clippy_pair_present {
        "cargo +1.98.1 clippy --version\nCARGO_TARGET_DIR=/run/koolade-runtime-qa/cargo-target cargo +1.98.1 clippy --locked --all-targets -- -D warnings\n"
    } else {
        ""
    };

    let mut run = request(
        task,
        &format!(
            "set -eu\ncargo +1.98.1 fmt --all --check\ncargo +1.98.1 nextest --version\n{clippy_check}"
        ),
    );
    run.mode = ExecutionModeV1::Verification;
    run.image_digest = RUST_IMAGE.into();
    run.resource_budget.temporary_disk_bytes = 1024 * 1024 * 1024;
    run.deadline_unix_ms = super::support::now_unix_ms() + 240_000;
    run.policy = crate::execution::policy::ExecutionPolicyV1::for_mode(
        ExecutionModeV1::Verification,
        run.resource_budget.clone(),
        Default::default(),
    )
    .expect("fixture Verification policy")
    .without_scoped_workspace_write();
    let _cleanup = container_cleanup(&run);
    let (_lease, handle) = prepare_and_start(&engine, &run).await;
    let id = container_id(&engine, &handle);
    engine
        .exec(&handle, &run)
        .await
        .expect("run staged Verification quality tools");
    let result = engine
        .collect_artifacts(&handle)
        .await
        .expect("collect Verification result");
    assert_eq!(result.exit_code, Some(0), "{result:?}");
    let events = engine
        .events(&handle, EventPageRequestV1::new(0, 256).unwrap())
        .await
        .expect("read Verification tool command output");
    assert!(
        events.iter().any(|event| matches!(
            &event.event,
            ExecutionEventKindV1::Stdout { chunk } if chunk.contains("cargo-nextest 0.9.148")
        )),
        "nextest output must include cargo-nextest 0.9.148: {events:?}"
    );
    assert_eq!(fs::read_to_string(source).unwrap(), contents);
    for tool in [
        "quality-tools",
        "rustfmt",
        "cargo-fmt",
        "cargo-nextest",
        "cargo-clippy",
        "clippy-driver",
    ] {
        assert!(
            !clone.join(tool).exists(),
            "{tool} must stay outside the task clone"
        );
    }
    if clippy_pair_present {
        assert!(
            events.iter().any(|event| matches!(
                &event.event,
                ExecutionEventKindV1::Stdout { chunk } if chunk.contains("clippy")
            )),
            "Clippy output must be present when the optional pair is supplied: {events:?}"
        );
    }
    engine
        .release(&handle)
        .await
        .expect("remove integration container");
    assert!(
        matches!(
            engine
                .docker
                .inspect_container(
                    &id,
                    Some(
                        bollard::query_parameters::InspectContainerOptionsBuilder::default()
                            .size(false)
                            .build(),
                    ),
                )
                .await,
            Err(bollard::errors::Error::DockerResponseServerError {
                status_code: 404,
                ..
            })
        ),
        "release must remove the Docker container"
    );
}
