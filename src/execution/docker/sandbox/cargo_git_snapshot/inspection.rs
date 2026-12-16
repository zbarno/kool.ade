use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    process::Stdio,
};

use crate::execution::errors::ExecutionError;

use super::{
    super::ValidatedWorkspace, denied, git_process, head::ResolvedHead, snapshot_fs, source_objects,
};

const MAX_INDEX_OBJECTS: usize = 100_000;

pub(super) fn populate(
    execution_root: &Path,
    git: &Path,
    workspace: &ValidatedWorkspace,
    head: &ResolvedHead,
    index_bytes: &[u8],
) -> Result<(), ExecutionError> {
    reject_indirect_history(workspace)?;
    let source_git = execution_root.join("source-git");
    create_isolated_git(&source_git, head, head.commit.len() == 64)?;
    snapshot_fs::write_snapshot_file(&source_git, "index", index_bytes)?;
    source_objects::copy_object_store(workspace, &source_git.join("objects"), head.commit.len())?;
    let mut objects = reachable_object_ids(execution_root, &source_git, &head.commit)?
        .into_iter()
        .collect::<BTreeSet<_>>();
    objects.extend(index_object_ids(
        execution_root,
        &source_git,
        head.commit.len(),
    )?);
    if objects.len() > MAX_INDEX_OBJECTS * 4 {
        return Err(denied("Git inspection history exceeds the staging limit"));
    }

    let pack_dir = git.join("objects/pack");
    snapshot_fs::create_readable_directory(&pack_dir)?;
    let incoming = pack_dir.join("incoming.pack");
    let pack_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(&incoming)
        .map_err(|_| denied("Git inspection staging is unavailable"))?;
    write_config(git, head.commit.len() == 64)?;
    let pack_deadline = git_process::deadline();
    git_process::pack_objects(
        execution_root,
        &source_git,
        &objects.into_iter().collect::<Vec<_>>(),
        pack_file,
        pack_deadline,
    )?;
    git_process::index_pack(git, &incoming, pack_deadline)?;
    validate_source_after_pack(workspace, head, index_bytes)?;
    fs::remove_file(&incoming).map_err(|_| denied("Git inspection staging cleanup failed"))?;
    fs::remove_dir_all(&source_git).map_err(|_| denied("Git inspection staging cleanup failed"))?;
    make_pack_files_read_only(&pack_dir)
}

fn reject_indirect_history(workspace: &ValidatedWorkspace) -> Result<(), ExecutionError> {
    for path in [
        ["objects", "info", "alternates"].as_slice(),
        ["info", "grafts"].as_slice(),
        ["shallow"].as_slice(),
    ] {
        if workspace.git_file_exists_pinned(path)? {
            return Err(denied("Task clone Git history uses unsupported metadata"));
        }
    }
    let _ = workspace.open_git_directory_pinned(&["objects"])?;
    Ok(())
}

fn create_isolated_git(
    path: &Path,
    head: &ResolvedHead,
    sha256: bool,
) -> Result<(), ExecutionError> {
    fs::create_dir(path).map_err(|_| denied("Git inspection staging is unavailable"))?;
    source_objects::set_directory_mode(path)?;
    for relative in [
        "objects",
        "objects/info",
        "objects/pack",
        "refs",
        "refs/heads",
    ] {
        let child = path.join(relative);
        fs::create_dir(&child).map_err(|_| denied("Git inspection staging is unavailable"))?;
        source_objects::set_directory_mode(&child)?;
    }
    write_config(path, sha256)?;
    let staged_head = match &head.branch {
        Some(branch) => format!("ref: refs/heads/{branch}\n").into_bytes(),
        None => format!("{}\n", head.commit).into_bytes(),
    };
    snapshot_fs::write_snapshot_file(path, "HEAD", &staged_head)?;
    if let Some(branch) = &head.branch {
        snapshot_fs::write_branch_ref(path, branch, format!("{}\n", head.commit).as_bytes())?;
    }
    Ok(())
}

fn write_config(path: &Path, sha256: bool) -> Result<(), ExecutionError> {
    let config = if sha256 {
        b"[core]\n\trepositoryformatversion = 1\n[extensions]\n\tobjectFormat = sha256\n".as_slice()
    } else {
        b"[core]\n\trepositoryformatversion = 0\n".as_slice()
    };
    snapshot_fs::write_snapshot_file(path, "config", config)
}

fn validate_source_after_pack(
    workspace: &ValidatedWorkspace,
    expected_head: &ResolvedHead,
    expected_index: &[u8],
) -> Result<(), ExecutionError> {
    let current_head = super::head::resolve_head(workspace)?;
    if current_head.commit != expected_head.commit
        || current_head.source != expected_head.source
        || current_head.branch != expected_head.branch
    {
        return Err(denied("Task clone Git identity changed during staging"));
    }
    let current_index = workspace.open_git_file_pinned(&["index"])?;
    if snapshot_fs::read_index_bytes(current_index)? != expected_index {
        return Err(denied("Task clone Git identity changed during staging"));
    }
    Ok(())
}

fn index_object_ids(
    execution_root: &Path,
    source_git: &Path,
    object_id_len: usize,
) -> Result<Vec<String>, ExecutionError> {
    const MAX_INDEX_LIST_BYTES: u64 = 64 * 1024 * 1024;
    let output_path = execution_root.join("index-objects");
    let output_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(&output_path)
        .map_err(|_| denied("Git inspection staging is unavailable"))?;
    let result = (|| {
        let mut command = git_process::git_command(source_git);
        command
            .args(["ls-files", "--stage", "-z"])
            .stdin(Stdio::null())
            .stdout(Stdio::from(output_file))
            .stderr(Stdio::null());
        git_process::set_process_limits(&mut command, MAX_INDEX_LIST_BYTES);
        let mut child = command
            .spawn()
            .map_err(|_| denied("Git inspection index is malformed"))?;
        if !git_process::wait_bounded(&mut child)? {
            return Err(denied("Git inspection index is malformed or timed out"));
        }
        let listing =
            fs::read(&output_path).map_err(|_| denied("Git inspection index is unavailable"))?;
        if listing.len() as u64 > MAX_INDEX_LIST_BYTES {
            return Err(denied("Git inspection index exceeds the staging limit"));
        }
        let mut ids = BTreeSet::new();
        for entry in listing
            .split(|byte| *byte == 0)
            .filter(|entry| !entry.is_empty())
        {
            let header_end = entry
                .iter()
                .position(|byte| *byte == b'\t')
                .ok_or_else(|| denied("Git inspection index is malformed"))?;
            let header = std::str::from_utf8(&entry[..header_end])
                .map_err(|_| denied("Git inspection index is malformed"))?;
            let fields = header.split_ascii_whitespace().collect::<Vec<_>>();
            if fields.len() != 3
                || !matches!(fields[0], "100644" | "100755" | "120000" | "160000")
                || !source_objects::valid_object_id(fields[1], object_id_len)
                || !matches!(fields[2], "0" | "1" | "2" | "3")
            {
                return Err(denied("Git inspection index is malformed"));
            }
            if fields[0] == "160000" {
                continue;
            }
            ids.insert(fields[1].to_owned());
            if ids.len() > MAX_INDEX_OBJECTS {
                return Err(denied("Git inspection index exceeds the staging limit"));
            }
        }
        Ok(ids.into_iter().collect())
    })();
    let _ = fs::remove_file(output_path);
    result
}

fn reachable_object_ids(
    execution_root: &Path,
    source_git: &Path,
    head: &str,
) -> Result<Vec<String>, ExecutionError> {
    const MAX_REACHABLE_LIST_BYTES: u64 = 64 * 1024 * 1024;
    let output_path = execution_root.join("index-objects");
    let output_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(&output_path)
        .map_err(|_| denied("Git inspection staging is unavailable"))?;
    let result = (|| {
        let mut command = git_process::git_command(source_git);
        command
            .args(["rev-list", "--objects", "--no-object-names", head])
            .stdin(Stdio::null())
            .stdout(Stdio::from(output_file))
            .stderr(Stdio::null());
        git_process::set_process_limits(&mut command, MAX_REACHABLE_LIST_BYTES);
        let mut child = command
            .spawn()
            .map_err(|_| denied("Git inspection history is malformed"))?;
        if !git_process::wait_bounded(&mut child)? {
            return Err(denied("Git inspection history is malformed or timed out"));
        }
        let listing =
            fs::read(&output_path).map_err(|_| denied("Git inspection history is unavailable"))?;
        if listing.len() as u64 > MAX_REACHABLE_LIST_BYTES {
            return Err(denied("Git inspection history exceeds the staging limit"));
        }
        let mut ids = BTreeSet::new();
        for line in listing
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
        {
            let value = std::str::from_utf8(line)
                .map_err(|_| denied("Git inspection history is malformed"))?;
            if !source_objects::valid_object_id(value, head.len()) {
                return Err(denied("Git inspection history is malformed"));
            }
            ids.insert(value.to_owned());
            if ids.len() > MAX_INDEX_OBJECTS * 4 {
                return Err(denied("Git inspection history exceeds the staging limit"));
            }
        }
        Ok(ids.into_iter().collect())
    })();
    let _ = fs::remove_file(output_path);
    result
}

pub(super) fn validate_snapshot_index(git: &Path) -> Result<(), ExecutionError> {
    git_process::validate_snapshot_index(git)
}

fn make_pack_files_read_only(pack_dir: &Path) -> Result<(), ExecutionError> {
    for entry in
        fs::read_dir(pack_dir).map_err(|_| denied("Git inspection staging is unavailable"))?
    {
        let path = entry
            .map_err(|_| denied("Git inspection staging is unavailable"))?
            .path();
        let metadata =
            fs::symlink_metadata(&path).map_err(|_| denied("Git inspection staging is unsafe"))?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err(denied("Git inspection staging is unsafe"));
        }
        fs::set_permissions(path, fs::Permissions::from_mode(0o444))
            .map_err(|_| denied("Git inspection staging permissions could not be set"))?;
    }
    Ok(())
}
