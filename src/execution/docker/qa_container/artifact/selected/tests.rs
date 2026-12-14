use super::{snapshot_selected_files, snapshot_selected_files_with_elf_limit};
use sha2::{Digest, Sha256};
use std::fs;

#[test]
fn selected_artifact_archive_keeps_parent_directories_writable_for_extraction() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("dist")).unwrap();
    fs::write(root.path().join("dist/index.html"), "fixture").unwrap();
    let hash = format!("{:x}", Sha256::digest(b"fixture"));
    let expected = std::collections::BTreeMap::from([("dist/index.html".into(), hash)]);
    let (upload, _) =
        snapshot_selected_files(root.path(), &["dist/index.html".into()], &expected, 1024).unwrap();
    let mut archive = tar::Archive::new(upload.archive.as_slice());
    let directory = archive.entries().unwrap().next().unwrap().unwrap();
    assert!(directory.header().entry_type().is_dir());
    assert_eq!(directory.header().mode().unwrap() & 0o777, 0o755);
}

#[test]
fn non_elf_input_above_the_ordinary_limit_is_rejected_before_bulk_read() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("app");
    fs::write(&path, b"text").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(65 * 1024 * 1024)
        .unwrap();
    let expected = std::collections::BTreeMap::from([("app".into(), "0".repeat(64))]);
    assert!(
        snapshot_selected_files_with_elf_limit(
            root.path(),
            &["app".into()],
            &expected,
            64 * 1024 * 1024,
            crate::runtime_qa::MAX_VERIFIED_DESKTOP_EXECUTABLE_BYTES,
        )
        .is_err()
    );
}

#[test]
fn streamed_archive_preserves_sorted_paths_and_wire_digest() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("z")).unwrap();
    fs::create_dir_all(root.path().join("a")).unwrap();
    fs::write(root.path().join("z/b"), b"second payload").unwrap();
    fs::write(root.path().join("a/a"), b"first payload").unwrap();
    let expected = std::collections::BTreeMap::from([
        (
            "z/b".into(),
            format!("{:x}", Sha256::digest(b"second payload")),
        ),
        (
            "a/a".into(),
            format!("{:x}", Sha256::digest(b"first payload")),
        ),
    ]);
    let selected = vec!["z/b".into(), "a/a".into()];
    let (upload, digest) = snapshot_selected_files(root.path(), &selected, &expected, 128).unwrap();
    let mut expected_digest = Sha256::new();
    for (path, bytes) in [("a/", b"".as_slice()), ("z/", b"".as_slice())] {
        expected_digest.update(path.as_bytes());
        expected_digest.update([0]);
        expected_digest.update(bytes);
    }
    for (path, bytes) in [
        ("a/a", b"first payload".as_slice()),
        ("z/b", b"second payload".as_slice()),
    ] {
        expected_digest.update(path.as_bytes());
        expected_digest.update([0]);
        expected_digest.update(bytes);
    }
    assert_eq!(digest, format!("{:x}", expected_digest.finalize()));
    let entries = tar::Archive::new(upload.archive.as_slice())
        .entries()
        .unwrap()
        .map(|entry| {
            entry
                .unwrap()
                .path()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect::<Vec<_>>();
    assert_eq!(entries, ["a/", "z/", "a/a", "z/b"]);
}

#[test]
fn streamed_capture_enforces_elf_limit_boundary_and_receipt_after_serialization() {
    let root = tempfile::tempdir().unwrap();
    let bytes = b"\x7fELFpayload";
    fs::write(root.path().join("app"), bytes).unwrap();
    let selected = ["app".to_owned()];
    let expected =
        std::collections::BTreeMap::from([("app".into(), format!("{:x}", Sha256::digest(bytes)))]);
    assert!(
        snapshot_selected_files_with_elf_limit(root.path(), &selected, &expected, 4, bytes.len())
            .is_ok()
    );
    assert!(
        snapshot_selected_files_with_elf_limit(
            root.path(),
            &selected,
            &expected,
            4,
            bytes.len() - 1
        )
        .is_err()
    );
    let tampered = std::collections::BTreeMap::from([("app".into(), "0".repeat(64))]);
    assert!(
        snapshot_selected_files_with_elf_limit(root.path(), &selected, &tampered, 4, bytes.len())
            .is_err()
    );
}

#[cfg(unix)]
#[test]
fn selected_artifact_root_symlink_is_rejected() {
    let root = tempfile::tempdir().unwrap();
    let real = root.path().join("real");
    fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, root.path().join("linked")).unwrap();
    assert!(
        snapshot_selected_files(
            &root.path().join("linked"),
            &["app".into()],
            &std::collections::BTreeMap::from([("app".into(), "0".repeat(64))]),
            1024,
        )
        .is_err()
    );
}
