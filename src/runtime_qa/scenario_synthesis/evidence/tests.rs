use super::*;

fn evidence() -> QaScenarioSourceEvidenceV1 {
    QaScenarioSourceEvidenceV1::seal(vec![QaScenarioArtifactEvidenceV1 {
        path: "dist/index.html".into(),
        content: "<main>approved page</main>".into(),
        sha256: digest(b"<main>approved page</main>"),
    }])
    .unwrap()
}

#[test]
fn source_evidence_digest_binds_text_and_rejects_mutation() {
    let evidence = evidence();
    evidence.validate_integrity().unwrap();
    let mut changed = evidence.clone();
    changed.artifacts[0]
        .content
        .push_str("<script>bad</script>");
    assert!(changed.validate_integrity().is_err());
}

#[test]
fn combined_feedback_accepts_two_maximum_sources_and_rejects_oversize() {
    let combined = format!(
        "{}{}{}",
        "f".repeat(QaScenarioSourceEvidenceV1::MAX_FEEDBACK_SOURCE_BYTES),
        QaScenarioSourceEvidenceV1::OBSERVATIONS_SEPARATOR,
        "o".repeat(QaScenarioSourceEvidenceV1::MAX_FEEDBACK_SOURCE_BYTES),
    );
    assert_eq!(
        combined.len(),
        QaScenarioSourceEvidenceV1::MAX_COMBINED_FEEDBACK_BYTES
    );
    evidence()
        .clone()
        .with_feedback(Some(combined.clone()))
        .unwrap()
        .validate_integrity()
        .unwrap();

    assert!(
        evidence()
            .with_feedback(Some(format!("{combined}x")))
            .is_err()
    );
}

#[test]
fn approved_context_is_typed_bound_and_included_in_integrity_and_total_bounds() {
    let evidence = evidence()
        .with_approved_requirement_context(
            "feature-1".into(),
            "a".repeat(64),
            "REQ-001: Keep the record.\nAC-001: Show the record.".into(),
        )
        .unwrap();
    evidence.validate_integrity().unwrap();

    let mut changed = evidence.clone();
    changed
        .approved_requirement_context
        .as_mut()
        .unwrap()
        .content
        .push('!');
    assert!(changed.validate_integrity().is_err());
}

#[test]
fn approved_plan_looking_repository_path_remains_build_artifact_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let path = "approved-plan/example/requirements.txt".to_owned();
    let content = b"Repository fixture content, not lifecycle evidence.";
    std::fs::create_dir_all(temp.path().join("approved-plan/example")).unwrap();
    std::fs::write(temp.path().join(&path), content).unwrap();
    let hashes = [(path.clone(), digest(content))].into();
    let evidence = QaScenarioSourceEvidenceV1::from_prepared(
        temp.path(),
        std::slice::from_ref(&path),
        &hashes,
    )
    .unwrap();
    assert_eq!(
        evidence.artifacts[0].content,
        String::from_utf8_lossy(content)
    );
    assert!(evidence.approved_requirement_context.is_none());
}

#[test]
fn legacy_source_evidence_without_optional_context_still_deserializes() {
    let mut value = serde_json::to_value(evidence()).unwrap();
    value
        .as_object_mut()
        .unwrap()
        .remove("approved_requirement_context");
    value
        .as_object_mut()
        .unwrap()
        .remove("functional_test_evidence");
    let decoded: QaScenarioSourceEvidenceV1 = serde_json::from_value(value).unwrap();
    assert!(decoded.approved_requirement_context.is_none());
    decoded.validate_integrity().unwrap();
}

mod functional;

#[test]
fn offline_git_fixture_evidence_uses_receipt_bound_notes_without_reading_the_binary() {
    let temp = tempfile::tempdir().unwrap();
    let bundle_path = "fixture.bundle".to_owned();
    let notes_path = format!("{bundle_path}.md");
    let notes = b"Open the local checkout and inspect its spec.";
    std::fs::write(temp.path().join(&notes_path), notes).unwrap();
    let hashes = [
        (bundle_path.clone(), "a".repeat(64)),
        (notes_path.clone(), digest(notes)),
    ]
    .into();
    let paths = [bundle_path.clone(), notes_path.clone()];
    let evidence =
        QaScenarioSourceEvidenceV1::from_git_fixture(temp.path(), &paths, &hashes, &bundle_path)
            .unwrap();
    evidence.validate_integrity().unwrap();
    assert!(evidence.artifacts[0].content.contains(&"a".repeat(64)));
    assert_eq!(evidence.artifacts[1].content.as_bytes(), notes);

    std::fs::write(temp.path().join(notes_path), b"Unapproved notes").unwrap();
    assert!(
        QaScenarioSourceEvidenceV1::from_git_fixture(temp.path(), &paths, &hashes, &bundle_path)
            .is_err()
    );
}

#[test]
fn evidence_reader_accepts_only_receipt_verified_regular_text_artifacts() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("dist")).unwrap();
    let bytes = b"<main>approved page</main>";
    std::fs::write(temp.path().join("dist/index.html"), bytes).unwrap();
    let path = "dist/index.html".to_owned();
    let hashes = [(path.clone(), digest(bytes))].into();
    let evidence = QaScenarioSourceEvidenceV1::from_prepared(
        temp.path(),
        std::slice::from_ref(&path),
        &hashes,
    )
    .unwrap();
    assert_eq!(
        evidence.artifacts[0].content,
        String::from_utf8_lossy(bytes)
    );
    let stale = [(path.clone(), digest(b"old bytes"))].into();
    assert!(QaScenarioSourceEvidenceV1::from_prepared(
        temp.path(),
        std::slice::from_ref(&path),
        &stale,
    )
    .is_err());
}
