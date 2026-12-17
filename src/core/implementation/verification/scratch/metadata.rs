use std::{fs, path::Path};

pub(super) fn reject_git_routing_environment(
    mut is_set: impl FnMut(&str) -> bool,
) -> anyhow::Result<()> {
    const ROUTING_VARIABLES: &[&str] = &[
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_OBJECT_DIRECTORY_RELATIVE",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES_RELATIVE",
        "GIT_NAMESPACE",
    ];
    for name in ROUTING_VARIABLES {
        anyhow::ensure!(
            !is_set(name),
            "Cannot create report verification clone while {name} is set"
        );
    }
    Ok(())
}

pub(super) fn validate_owned_clone_git_metadata(clone: &Path) -> anyhow::Result<()> {
    let git_dir = clone.join(".git");
    let git_metadata = fs::symlink_metadata(&git_dir)?;
    anyhow::ensure!(
        git_metadata.is_dir() && !git_metadata.file_type().is_symlink(),
        "Report verification clone has no real .git directory"
    );
    anyhow::ensure!(
        !super::path_entry_exists(&git_dir.join("commondir"))?,
        "Report verification clone uses a shared Git directory"
    );

    let index_path = git_dir.join("index");
    let index_metadata = fs::symlink_metadata(&index_path)?;
    anyhow::ensure!(
        index_metadata.is_file()
            && !index_metadata.file_type().is_symlink()
            && has_single_link(&index_metadata),
        "Report verification clone index is not a private regular file"
    );
    let mut has_shared_index = false;
    for entry in fs::read_dir(&git_dir)? {
        has_shared_index |= entry?
            .file_name()
            .to_string_lossy()
            .starts_with("sharedindex.");
    }
    anyhow::ensure!(
        !has_shared_index,
        "Report verification clone uses a split Git index"
    );
    Ok(())
}

fn has_single_link(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    metadata.nlink() == 1
}
