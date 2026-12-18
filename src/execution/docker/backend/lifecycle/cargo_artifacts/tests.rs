use super::*;
use crate::execution::{
    contract::{ExecutionModeV1, ResourceBudgetV1},
    policy::ExecutionPolicyV1,
};
use flate2::{Compression, write::GzEncoder};
use std::{collections::BTreeSet, fs, sync::Arc};

mod archive;
mod key;
mod store;

fn wrapped(command: &str) -> String {
    format!(
        "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=1; /bin/sh -c '{command}'"
    )
}

pub(super) fn key() -> CargoArtifactKeyV1 {
    CargoArtifactKeyV1 {
        project_id: "project-a".into(),
        task_id: "task-a".into(),
        mode: ExecutionModeV1::Implementation,
        image_digest: "sha256:locked".into(),
        policy: ExecutionPolicyV1::for_mode(
            ExecutionModeV1::Implementation,
            ResourceBudgetV1::default(),
            BTreeSet::new(),
        )
        .unwrap(),
        command: vec![wrapped(
            "cargo +1.98.1 test --locked --offline --lib focused",
        )],
        working_directory_relative: ".".into(),
        environment_allowlist: BTreeSet::new(),
        dependency_cache_refs: vec![],
        build_profile: "dev-debug=0;test-debug=0;incremental=0;schema=1".into(),
        source_sha256: "source-a".into(),
        cargo_inputs_sha256: "inputs-a".into(),
        staged_git_identity: None,
        nextest_dependency_source_sha256: None,
    }
}

pub(super) fn archive() -> Vec<u8> {
    let gzip = GzEncoder::new(Vec::new(), Compression::fast());
    let mut tar = tar::Builder::new(gzip);
    let mut header = tar::Header::new_gnu();
    header.set_size(4);
    header.set_mode(0o600);
    header.set_cksum();
    tar.append_data(&mut header, "./debug/deps/libfixture.rlib", &b"code"[..])
        .unwrap();
    tar.into_inner().unwrap().finish().unwrap()
}
