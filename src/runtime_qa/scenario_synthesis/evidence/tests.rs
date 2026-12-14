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
    assert!(
            QaScenarioSourceEvidenceV1::from_prepared(
                temp.path(),
                std::slice::from_ref(&path),
                &stale,
            )
            .is_err()
        );
}
