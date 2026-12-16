use super::*;
use std::{
    fs,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    time::{Duration, Instant},
};

const EXECUTION_ID: &str = "6e1a2f67-8203-45e4-a6aa-f0ed30ceec9f";

#[test]
fn store_uses_owner_only_directory_and_uuid_filename() {
    let staging = tempfile::tempdir().unwrap();
    fs::set_permissions(staging.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        fs::metadata(staging.path()).unwrap().permissions().mode() & 0o777,
        0o755
    );
    store(staging.path(), EXECUTION_ID, b"<testsuites/>").unwrap();
    assert_eq!(
        fs::metadata(staging.path()).unwrap().permissions().mode() & 0o777,
        0o755
    );

    let directory = staging.path().join("nextest-reports");
    let report = directory.join(format!("{EXECUTION_ID}.xml"));
    assert_eq!(
        fs::metadata(directory).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(report).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn store_rejects_symlink_staging_root_and_report_directory() {
    let parent = tempfile::tempdir().unwrap();
    let target = parent.path().join("target");
    fs::create_dir(&target).unwrap();
    let symlink = parent.path().join("staging-link");
    std::os::unix::fs::symlink(&target, &symlink).unwrap();
    assert!(store(&symlink, EXECUTION_ID, b"report").is_err());

    let staging = tempfile::tempdir().unwrap();
    let outside = parent.path().join("outside");
    fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(outside, staging.path().join("nextest-reports")).unwrap();
    assert!(store(staging.path(), EXECUTION_ID, b"report").is_err());
}

#[test]
fn lock_contention_is_nonblocking_and_falls_back() {
    let staging = tempfile::tempdir().unwrap();
    let directory = staging.path().join("nextest-reports");
    ensure_private_directory(&directory).unwrap();
    let lock_path = directory.join(".lock");
    let held = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(lock_path)
        .unwrap();
    held.lock_exclusive().unwrap();

    let started = Instant::now();
    assert!(store(staging.path(), EXECUTION_ID, b"report").is_err());
    assert!(started.elapsed() < Duration::from_secs(1));

    FileExt::unlock(&held).unwrap();
}

#[test]
fn report_directory_iteration_has_a_fixed_limit() {
    let staging = tempfile::tempdir().unwrap();
    let directory = staging.path().join("nextest-reports");
    ensure_private_directory(&directory).unwrap();
    for index in 0..=MAX_DIRECTORY_ENTRIES {
        fs::write(directory.join(format!("unknown-{index}")), []).unwrap();
    }

    assert!(store(staging.path(), EXECUTION_ID, b"report").is_err());
}

#[test]
fn execution_report_names_must_be_canonical_uuids() {
    let staging = tempfile::tempdir().unwrap();
    assert!(store(staging.path(), "../escape", b"report").is_err());
    assert!(!staging.path().join("escape.xml").exists());
}

#[test]
fn retention_keeps_report_count_within_the_bound() {
    let staging = tempfile::tempdir().unwrap();
    for _ in 0..=MAX_REPORT_COUNT {
        let execution_id = uuid::Uuid::new_v4().hyphenated().to_string();
        store(staging.path(), &execution_id, b"report").unwrap();
    }

    assert_eq!(
        retained_reports(&staging.path().join("nextest-reports"))
            .unwrap()
            .len(),
        MAX_REPORT_COUNT
    );
}
