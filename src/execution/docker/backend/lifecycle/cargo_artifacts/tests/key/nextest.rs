use super::*;

#[test]
fn unpinned_focused_producer_key_matches_the_generic_fallback_identity() {
    let mut nextest = key();
    nextest.mode = ExecutionModeV1::Verification;
    nextest.policy = ExecutionPolicyV1::for_mode(
        ExecutionModeV1::Verification,
        ResourceBudgetV1::default(),
        BTreeSet::new(),
    )
    .unwrap();
    nextest.command =
        vec!["cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast".into()];
    nextest.nextest_dependency_source_sha256 = Some("target-free-source".into());

    let mut independently_built_producer = nextest.clone();
    independently_built_producer.command =
        vec!["cargo test --locked --offline --lib example_test".into()];
    independently_built_producer.source_sha256 = "target-free-source".into();
    independently_built_producer.nextest_dependency_source_sha256 = None;
    assert_eq!(
        independently_built_producer.id().unwrap(),
        nextest
            .focused_test_nextest_producer()
            .unwrap()
            .id()
            .unwrap()
    );
}

#[test]
fn target_fallback_preserves_report_and_prunes_only_empty_debug_directories() {
    use crate::persistence::execution_records::{
        ExecutionWorkspaceEntryKindV1 as Kind, ExecutionWorkspaceEntryV1 as Entry,
    };
    let directory = |path: &str| Entry {
        relative_path: path.into(),
        kind: Kind::Directory,
        sha256: None,
        size_bytes: 0,
        mode: 0,
    };
    let report = || Entry {
        relative_path: "target/nextest/default/nextest.xml".into(),
        kind: Kind::File,
        sha256: Some("report-content".into()),
        size_bytes: 14,
        mode: 0o644,
    };
    let regular = ["target", "target/nextest", "target/nextest/default"]
        .map(directory)
        .into_iter()
        .chain([report()])
        .collect::<Vec<_>>();
    assert!(!super::super::super::key::has_nonempty_target_tree(
        &regular
    ));

    let mut all_targets = regular.clone();
    all_targets.extend([
        directory("target/debug"),
        directory("target/debug/examples"),
    ]);
    assert!(!super::super::super::key::has_nonempty_target_tree(
        &all_targets
    ));
    let fallback = super::super::super::key::without_generated_targets(&all_targets);
    assert_eq!(fallback, regular);
    assert_eq!(
        workspace_fingerprints(&fallback).0,
        workspace_fingerprints(&regular).0
    );

    let mut changed_report = regular.clone();
    let report_file = changed_report.last_mut().unwrap();
    report_file.mode = 0o600;
    assert_ne!(
        workspace_fingerprints(&regular).0,
        workspace_fingerprints(&changed_report).0
    );
    changed_report.last_mut().unwrap().mode = 0o644;
    changed_report.last_mut().unwrap().sha256 = Some("different-content".into());
    assert_ne!(
        workspace_fingerprints(&regular).0,
        workspace_fingerprints(&changed_report).0
    );

    for bad in [
        Entry {
            relative_path: "target/nextest/default/other.xml".into(),
            ..report()
        },
        Entry {
            relative_path: "target/debug/file".into(),
            ..report()
        },
        directory("target/other"),
    ] {
        let mut entries = regular.clone();
        entries.push(bad);
        assert!(super::super::super::key::has_nonempty_target_tree(&entries));
    }

    let mut malformed_parents = regular;
    malformed_parents.retain(|entry| entry.relative_path != "target/nextest");
    assert!(super::super::super::key::has_nonempty_target_tree(
        &malformed_parents
    ));
}

#[test]
fn post_report_doc_key_tracks_only_the_observed_report_and_rejects_malformed_entries() {
    use crate::persistence::execution_records::{
        ExecutionWorkspaceEntryKindV1 as Kind, ExecutionWorkspaceEntryV1 as Entry,
    };
    let mut producer = key();
    producer.mode = ExecutionModeV1::Verification;
    producer.command =
        vec!["cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast".into()];
    let mut entries = ["target", "target/nextest", "target/nextest/default"]
        .map(|path| Entry {
            relative_path: path.into(),
            kind: Kind::Directory,
            sha256: None,
            size_bytes: 0,
            mode: 0o755,
        })
        .to_vec();
    entries.push(Entry {
        relative_path: "target/nextest/default/nextest.xml".into(),
        kind: Kind::File,
        sha256: Some("a".repeat(64)),
        size_bytes: 10,
        mode: 0o644,
    });
    let report = crate::execution::docker::sandbox::staging::NextestReportObservation {
        sha256: "b".repeat(64),
        size_bytes: 11,
    };
    let first = producer.doc_key_after_report(&entries, &report).unwrap();
    let changed_report = crate::execution::docker::sandbox::staging::NextestReportObservation {
        sha256: "d".repeat(64),
        size_bytes: 12,
    };
    assert_ne!(
        first.id().unwrap(),
        producer
            .doc_key_after_report(&entries, &changed_report)
            .unwrap()
            .id()
            .unwrap()
    );
    let mut unrelated = entries.clone();
    unrelated.push(Entry {
        relative_path: "README.md".into(),
        kind: Kind::File,
        sha256: Some("c".repeat(64)),
        size_bytes: 4,
        mode: 0o644,
    });
    assert_ne!(
        first.id().unwrap(),
        producer
            .doc_key_after_report(&unrelated, &report)
            .unwrap()
            .id()
            .unwrap()
    );
    let mut malformed = entries;
    malformed.pop();
    malformed.push(Entry {
        relative_path: "target/nextest/default/nextest.xml".into(),
        kind: Kind::Directory,
        sha256: None,
        size_bytes: 0,
        mode: 0o755,
    });
    assert!(producer.doc_key_after_report(&malformed, &report).is_none());
}

#[test]
fn target_fallback_prunes_the_five_generated_empty_directories_without_a_report() {
    use crate::persistence::execution_records::{
        ExecutionWorkspaceEntryKindV1 as Kind, ExecutionWorkspaceEntryV1 as Entry,
    };
    let generated = [
        "target",
        "target/debug",
        "target/debug/examples",
        "target/nextest",
        "target/nextest/default",
    ]
    .map(|relative_path| Entry {
        relative_path: relative_path.into(),
        kind: Kind::Directory,
        sha256: None,
        size_bytes: 0,
        mode: 0,
    });
    assert!(!super::super::super::key::has_nonempty_target_tree(
        &generated
    ));
    assert!(super::super::super::key::without_generated_targets(&generated).is_empty());
}
