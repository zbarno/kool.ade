use super::*;

#[cfg(unix)]
#[test]
fn capture_excludes_git_and_sync_applies_changes_through_directory_handles() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.0.join("nested/.git")).unwrap();
    fs::write(fixture.0.join("nested/.git/config"), b"nested repository").unwrap();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let snapshot = capture(&workspace, 1024 * 1024, false).unwrap();
    assert!(snapshot.manifest.contains_key(Path::new("source.txt")));
    assert!(
        !snapshot
            .manifest
            .keys()
            .any(|path| path.starts_with(".git"))
    );

    let archive = returned(&[("source.txt", b"updated"), ("created.txt", b"new")]);
    synchronize(&workspace, &snapshot, &archive, 1024 * 1024).unwrap();
    assert_eq!(fs::read(fixture.0.join("source.txt")).unwrap(), b"updated");
    assert_eq!(fs::read(fixture.0.join("created.txt")).unwrap(), b"new");
}

#[cfg(unix)]
#[test]
fn capture_excludes_case_variant_git_metadata() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.0.join(".GIT")).unwrap();
    fs::write(fixture.0.join(".GIT/config"), b"synthetic metadata").unwrap();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();

    let snapshot = capture(&workspace, 1024 * 1024, false).unwrap();

    assert!(
        snapshot
            .manifest
            .keys()
            .all(|path| !super::super::archive::contains_git_metadata(path))
    );
}

#[cfg(unix)]
#[test]
fn only_read_only_planning_snapshots_exclude_the_root_target_directory() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.0.join("target/debug")).unwrap();
    fs::write(fixture.0.join("target/debug/generated"), b"build output").unwrap();
    fs::create_dir_all(fixture.0.join("src/target")).unwrap();
    fs::write(fixture.0.join("src/target/module.rs"), b"source module").unwrap();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();

    let planning_snapshot =
        super::super::capture_planning_read_only(&workspace, 1024 * 1024).unwrap();
    assert!(
        !planning_snapshot
            .manifest
            .keys()
            .any(|path| path.starts_with("target"))
    );
    assert!(
        planning_snapshot
            .manifest
            .contains_key(Path::new("src/target/module.rs"))
    );

    let runtime_snapshots = [
        capture(&workspace, 1024 * 1024, true).unwrap(),
        capture_remote(&workspace, 1024 * 1024, true, &[]).unwrap(),
        capture_scoped(&workspace, ".", 1024 * 1024).unwrap(),
    ];
    for snapshot in runtime_snapshots {
        assert!(snapshot.manifest.contains_key(Path::new("target")));
        assert!(
            snapshot
                .manifest
                .contains_key(Path::new("target/debug/generated"))
        );
        assert!(
            snapshot
                .manifest
                .contains_key(Path::new("src/target/module.rs"))
        );
    }
}

#[cfg(unix)]
#[test]
fn capture_rejects_a_replaced_workspace_root_identity() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let moved = fixture.0.with_extension("moved");
    fs::rename(&fixture.0, &moved).unwrap();
    fs::create_dir_all(fixture.0.join(".git")).unwrap();
    fs::write(fixture.0.join("source.txt"), b"replacement clone").unwrap();

    let result = super::super::archive::capture(
        workspace.root(),
        workspace.root_identity(),
        None,
        1024 * 1024,
        false,
        100,
    );

    assert!(result.is_err());
    assert_eq!(
        fs::read(fixture.0.join("source.txt")).unwrap(),
        b"replacement clone"
    );
    assert_eq!(fs::read(moved.join("source.txt")).unwrap(), b"original");
    fs::remove_dir_all(moved).unwrap();
}

#[cfg(unix)]
#[test]
fn read_only_snapshot_uses_owner_writable_headers_for_sealed_extraction() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    fs::create_dir_all(fixture.0.join("nested/deeper")).unwrap();
    let source = fixture.0.join("nested/deeper/source.txt");
    fs::write(&source, b"read only").unwrap();
    fs::set_permissions(&source, fs::Permissions::from_mode(0o664)).unwrap();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let snapshot = capture(&workspace, 1024 * 1024, true).unwrap();
    assert!(matches!(
        snapshot.manifest.get(Path::new("nested/deeper/source.txt")),
        Some(super::super::archive::Fingerprint::File { mode: 0o664, .. })
    ));
    let mut archive = tar::Archive::new(Cursor::new(snapshot.archive));
    let mut checked_nested_file = false;
    for entry in archive.entries().unwrap() {
        let entry = entry.unwrap();
        let path = entry.path().unwrap().into_owned();
        if path.starts_with("nested") {
            let mode = entry.header().mode().unwrap();
            assert_eq!(
                mode & 0o222,
                0o200,
                "{path:?} is writable only during staging"
            );
            assert_eq!(
                entry.header().uid().unwrap(),
                10001,
                "{path:?} is staged with executor ownership metadata"
            );
            assert_eq!(
                entry.header().gid().unwrap(),
                10001,
                "{path:?} is staged with executor ownership metadata"
            );
            checked_nested_file |= path == Path::new("nested/deeper/source.txt");
        }
    }
    assert!(checked_nested_file);
}

#[cfg(unix)]
#[test]
fn capture_rejects_symlinked_and_hard_linked_source_files() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new();
    let outside = fixture.0.with_extension("outside");
    fs::write(&outside, b"outside").unwrap();
    symlink(&outside, fixture.0.join("linked.txt")).unwrap();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    assert!(capture(&workspace, 1024 * 1024, false).is_err());
    fs::remove_file(fixture.0.join("linked.txt")).unwrap();
    fs::hard_link(&outside, fixture.0.join("hardlinked.txt")).unwrap();
    assert!(capture(&workspace, 1024 * 1024, false).is_err());
    let _ = fs::remove_file(outside);
}

#[cfg(unix)]
#[test]
fn scoped_capture_round_trips_cargo_target_paths_over_tar_name_limit() {
    let fixture = Fixture::new();
    let relative = Path::new(
        "apps/web/evidence/.koolade-target/debug/.fingerprint/stack_fixture-68bc9dc8f0382166/test-bin-stack_fixture.json",
    );
    let file = fixture.0.join(relative);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"synthetic cargo target metadata").unwrap();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let snapshot = capture_scoped(&workspace, "apps/web", 1024 * 1024).unwrap();
    let entries =
        super::super::archive::parse_returned(&snapshot.archive, 1024 * 1024, 32).unwrap();
    assert!(entries.contains_key(Path::new(
        "evidence/.koolade-target/debug/.fingerprint/stack_fixture-68bc9dc8f0382166/test-bin-stack_fixture.json"
    )));
}
