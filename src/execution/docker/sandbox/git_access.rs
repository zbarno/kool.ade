use super::ValidatedWorkspace;
use super::cargo_git_snapshot;

pub(super) fn skip_snapshot_for_readable_metadata(
    inspection: bool,
    readable: impl FnOnce() -> bool,
) -> bool {
    !inspection && readable()
}

pub(super) fn readable(workspace: &ValidatedWorkspace) -> bool {
    use std::os::unix::fs::PermissionsExt;

    let Ok(git_directory) = workspace.open_git_directory_pinned(&[]) else {
        return false;
    };
    if !git_directory
        .metadata()
        .is_ok_and(|metadata| metadata.permissions().mode() & 0o001 != 0)
    {
        return false;
    }
    for file in ["index", "HEAD"] {
        let Ok(file) = workspace.open_git_file_pinned(&[file]) else {
            return false;
        };
        if !file
            .metadata()
            .is_ok_and(|metadata| metadata.permissions().mode() & 0o004 != 0)
        {
            return false;
        }
    }
    let Ok((_, source)) = cargo_git_snapshot::resolved_head_source(workspace) else {
        return false;
    };
    if source.len() == 1 && source[0] == "HEAD" {
        return true;
    }
    let components = source.iter().map(String::as_str).collect::<Vec<_>>();
    for count in 1..components.len() {
        let Ok(directory) = workspace.open_git_directory_pinned(&components[..count]) else {
            return false;
        };
        if !directory
            .metadata()
            .is_ok_and(|metadata| metadata.permissions().mode() & 0o001 != 0)
        {
            return false;
        }
    }
    let Ok(file) = workspace.open_git_file_pinned(&components) else {
        return false;
    };
    file.metadata()
        .is_ok_and(|metadata| metadata.permissions().mode() & 0o004 != 0)
}

#[cfg(test)]
#[path = "git_access_tests.rs"]
mod tests;
