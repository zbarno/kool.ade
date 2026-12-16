use super::{Fixture, ValidatedWorkspace, capture, synchronize_with_optional_nextest_report};
use std::fs;

#[test]
// Production boundary: this proves a new report is removed from task-clone
// stage-out only after private storage succeeds. It exercises parsing, the
// baseline check, directory pruning, and the sink together; a store unit test
// cannot prove stage-out suppression. Uses temp directories and a synthetic
// tar archive only; no Docker or network dependency, low setup cost.
fn new_nextest_report_moves_to_private_execution_store() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let snapshot = capture(&workspace, 1024 * 1024, false).unwrap();
    let report = b"<testsuites/>";
    let archive = returned_with_directories(report);
    let private = tempfile::tempdir().unwrap();
    let execution_id = "6e1a2f67-8203-45e4-a6aa-f0ed30ceec9f";

    synchronize_with_optional_nextest_report(
        &workspace,
        &snapshot,
        &archive,
        1024 * 1024,
        &[],
        None,
        Some((private.path().to_path_buf(), execution_id.to_owned())),
    )
    .unwrap();

    assert!(
        !fixture
            .0
            .join("target/nextest/default/nextest.xml")
            .exists()
    );
    assert!(!fixture.0.join("target").exists());
    assert_eq!(
        fs::read(
            private
                .path()
                .join(format!("nextest-reports/{execution_id}.xml"))
        )
        .unwrap(),
        report
    );
}

#[test]
// Production boundary: a report already present at baseline keeps ordinary
// synchronization semantics. This catches accidental suppression of tracked
// reports, which a store-only unit test cannot cover. Temp workspace and
// synthetic tar only; no Docker or network dependency, low setup cost.
fn preexisting_nextest_report_keeps_original_sync_behavior() {
    let fixture = Fixture::new();
    let path = fixture.0.join("target/nextest/default/nextest.xml");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, b"tracked baseline").unwrap();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let snapshot = capture(&workspace, 1024 * 1024, false).unwrap();
    let private = tempfile::tempdir().unwrap();

    synchronize_with_optional_nextest_report(
        &workspace,
        &snapshot,
        &returned_with_directories(b"<testsuites/>"),
        1024 * 1024,
        &[],
        None,
        Some((
            private.path().to_path_buf(),
            "6e1a2f67-8203-45e4-a6aa-f0ed30ceec9f".into(),
        )),
    )
    .unwrap();

    assert_eq!(fs::read(path).unwrap(), b"<testsuites/>");
    assert!(!private.path().join("nextest-reports").exists());
}

#[test]
// Production boundary: a private-store failure must not drop the report from
// normal workspace synchronization. Uses only temp files and a synthetic tar;
// no Docker or network dependency, low setup cost.
fn unavailable_nextest_report_store_falls_back_to_workspace_sync() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let snapshot = capture(&workspace, 1024 * 1024, false).unwrap();
    let unavailable = tempfile::NamedTempFile::new().unwrap();
    let report = b"<testsuites/>";

    synchronize_with_optional_nextest_report(
        &workspace,
        &snapshot,
        &returned_with_directories(report),
        1024 * 1024,
        &[],
        None,
        Some((
            unavailable.path().to_path_buf(),
            "6e1a2f67-8203-45e4-a6aa-f0ed30ceec9f".into(),
        )),
    )
    .unwrap();

    assert_eq!(
        fs::read(fixture.0.join("target/nextest/default/nextest.xml")).unwrap(),
        report
    );
}

fn returned_with_directories(report: &[u8]) -> Vec<u8> {
    use std::io::Cursor;
    let mut builder = tar::Builder::new(Vec::new());
    for directory in ["target", "target/nextest", "target/nextest/default"] {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Directory);
        header.set_path(directory).unwrap();
        header.set_size(0);
        header.set_mode(0o755);
        header.set_cksum();
        builder.append(&header, Cursor::new([])).unwrap();
    }
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Regular);
    header
        .set_path("target/nextest/default/nextest.xml")
        .unwrap();
    header.set_size(report.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    builder.append(&header, Cursor::new(report)).unwrap();
    builder.into_inner().unwrap()
}
