use super::*;

#[test]
fn staged_git_identity_changes_exact_and_dependency_cache_keys() {
    let legacy = super::key();
    let mut staged = legacy.clone();
    staged.staged_git_identity = Some("v1:staged-a".into());
    let mut changed = staged.clone();
    changed.staged_git_identity = Some("v1:staged-b".into());

    assert_ne!(legacy.id().unwrap(), staged.id().unwrap());
    assert_ne!(staged.id().unwrap(), changed.id().unwrap());
    assert_ne!(
        staged.dependency_id().unwrap(),
        changed.dependency_id().unwrap()
    );
}

#[test]
fn source_edits_invalidate_exact_outputs_but_keep_dependency_identity() {
    let original = key();
    let mut changed = original.clone();
    changed.source_sha256 = "same-size-edit-has-different-content-hash".into();
    assert_ne!(original.id().unwrap(), changed.id().unwrap());
    assert_eq!(
        original.dependency_id().unwrap(),
        changed.dependency_id().unwrap()
    );
}

#[test]
fn focused_test_filter_variants_reuse_exact_outputs() {
    let original = key();
    let mut other_filter = original.clone();
    other_filter.command = vec![wrapped(
        "cargo +1.98.1 test --locked --offline --lib another_test",
    )];
    assert_eq!(original.id().unwrap(), other_filter.id().unwrap());
    assert_eq!(
        original.dependency_id().unwrap(),
        other_filter.dependency_id().unwrap()
    );
}

#[test]
fn toolchain_and_cargo_configuration_changes_invalidate_artifacts() {
    let original = key();
    let mut other_toolchain = original.clone();
    other_toolchain.command = vec![wrapped(
        "cargo +1.99.0 test --locked --offline --lib focused",
    )];
    assert_ne!(original.id().unwrap(), other_toolchain.id().unwrap());
    assert_ne!(
        original.dependency_id().unwrap(),
        other_toolchain.dependency_id().unwrap()
    );

    let mut changed_configuration = original.clone();
    changed_configuration.cargo_inputs_sha256 = "different-config-content".into();
    assert_ne!(
        original.dependency_id().unwrap(),
        changed_configuration.dependency_id().unwrap()
    );

    let mut different_dependency_snapshot = original.clone();
    different_dependency_snapshot.dependency_cache_refs.push(
        crate::execution::contract::DependencyCacheRefV1 {
            ecosystem: crate::execution::contract::DependencyCacheEcosystemV1::Cargo,
            task_id: "task-a".into(),
            project_id: "project-a".into(),
            resolved_integrity: "lockfile-v1".into(),
            target_arch: "amd64".into(),
            target_id: "local".into(),
            manifest_sha256: "a".repeat(64),
            size_bytes: 1,
        },
    );
    assert_ne!(
        original.dependency_id().unwrap(),
        different_dependency_snapshot.dependency_id().unwrap()
    );
}

#[test]
fn wrapper_environment_is_part_of_the_artifact_key() {
    let original = key();
    let mut changed_wrapper = original.clone();
    changed_wrapper.command = vec![
        "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=2; /bin/sh -c 'cargo +1.98.1 test --locked --offline --lib focused'".into(),
    ];
    assert_ne!(original.id().unwrap(), changed_wrapper.id().unwrap());
    assert_ne!(
        original.dependency_id().unwrap(),
        changed_wrapper.dependency_id().unwrap()
    );
}

#[test]
fn incremental_profile_is_enabled_only_for_higher_memory_local_implementation() {
    use crate::execution::docker::sandbox::incremental_profile;
    assert!(!incremental_profile(
        ExecutionModeV1::Implementation,
        8 * 1024 * 1024 * 1024
    ));
    assert!(incremental_profile(
        ExecutionModeV1::Implementation,
        9 * 1024 * 1024 * 1024
    ));
    assert!(!incremental_profile(
        ExecutionModeV1::Verification,
        12 * 1024 * 1024 * 1024
    ));
}

#[test]
fn feature_and_target_differences_do_not_share_artifacts() {
    let original = key();
    let mut different_features = original.clone();
    different_features.command = vec![wrapped(
        "cargo +1.98.1 test --locked --offline --features extra --lib focused",
    )];
    assert_ne!(original.id().unwrap(), different_features.id().unwrap());
    assert_ne!(
        original.dependency_id().unwrap(),
        different_features.dependency_id().unwrap()
    );
    let mut different_target = original.clone();
    different_target.command = vec![wrapped(
        "cargo +1.98.1 test --locked --offline --target aarch64-unknown-linux-gnu --lib focused",
    )];
    assert_ne!(original.id().unwrap(), different_target.id().unwrap());
    assert_ne!(
        original.dependency_id().unwrap(),
        different_target.dependency_id().unwrap()
    );
}

#[test]
fn source_fingerprint_uses_content_for_same_size_edits_and_ignores_tar_mtime() {
    use crate::persistence::execution_records::{
        ExecutionWorkspaceEntryKindV1 as Kind, ExecutionWorkspaceEntryV1 as Entry,
    };
    let entries = |source_hash: &str| {
        vec![
            Entry {
                relative_path: "Cargo.toml".into(),
                kind: Kind::File,
                sha256: Some("c".repeat(64)),
                size_bytes: 100,
                mode: 0o644,
            },
            Entry {
                relative_path: "src/lib.rs".into(),
                kind: Kind::File,
                sha256: Some(source_hash.into()),
                size_bytes: 512,
                mode: 0o644,
            },
        ]
    };
    let first = workspace_fingerprints(&entries(&"a".repeat(64)));
    let edited = workspace_fingerprints(&entries(&"b".repeat(64)));
    assert_ne!(first.0, edited.0);
    assert_eq!(first.1, edited.1);
    let deleted_input = workspace_fingerprints(&entries(&"a".repeat(64))[..1]);
    assert_ne!(first.0, deleted_input.0);

    let mut config_changed = entries(&"a".repeat(64));
    config_changed.push(Entry {
        relative_path: ".cargo/config.toml".into(),
        kind: Kind::File,
        sha256: Some("d".repeat(64)),
        size_bytes: 20,
        mode: 0o644,
    });
    let configured = workspace_fingerprints(&config_changed);
    assert_ne!(first.0, configured.0);
    assert_ne!(first.1, configured.1);
    let mut changed_manifest = entries(&"a".repeat(64));
    changed_manifest[0].sha256 = Some("e".repeat(64));
    assert_ne!(first.1, workspace_fingerprints(&changed_manifest).1);

    let mut staged_target_input = entries(&"a".repeat(64));
    staged_target_input.push(Entry {
        relative_path: "target/generated/included.rs".into(),
        kind: Kind::File,
        sha256: Some("f".repeat(64)),
        size_bytes: 64,
        mode: 0o644,
    });
    assert_ne!(first.0, workspace_fingerprints(&staged_target_input).0);
    let mut edited_staged_target = staged_target_input.clone();
    edited_staged_target.last_mut().unwrap().sha256 = Some("0".repeat(64));
    assert_ne!(
        workspace_fingerprints(&staged_target_input).0,
        workspace_fingerprints(&edited_staged_target).0
    );

    let mut staged_git_input = entries(&"a".repeat(64));
    staged_git_input.push(Entry {
        relative_path: "nested/.git/HEAD".into(),
        kind: Kind::File,
        sha256: Some("9".repeat(64)),
        size_bytes: 64,
        mode: 0o644,
    });
    assert_ne!(first.0, workspace_fingerprints(&staged_git_input).0);
}
