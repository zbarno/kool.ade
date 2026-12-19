use super::*;
const MAX_REQUIRED_SOURCE_PATH_BYTES: usize = 192;

pub(super) fn changed_from_reviewed(repo: &Path, runner: &Runner, head: &str, path: &str) -> bool {
    if !crate::core::implementation::repair_checklist::safe_required_source_path(path)
        || super::required_test_calls::ensure_regular_no_symlink(repo, path).is_err()
    {
        return false;
    }
    let Ok(tree_entry) = runner.git_output_bounded(
        repo,
        &["ls-tree", "-z", head, "--", path],
        MAX_REQUIRED_SOURCE_PATH_BYTES as u64 + 64,
    ) else {
        return false;
    };
    let Some((metadata, reviewed_path)) = tree_entry.trim_end_matches('\0').split_once('\t') else {
        return false;
    };
    let mut fields = metadata.split_whitespace();
    if reviewed_path != path
        || !matches!(fields.next(), Some("100644" | "100755"))
        || fields.next() != Some("blob")
        || fields
            .next()
            .is_none_or(|oid| oid.is_empty() || !oid.bytes().all(|byte| byte.is_ascii_hexdigit()))
        || fields.next().is_some()
    {
        return false;
    }
    let object = format!("{head}:{path}");
    let Ok(kind) = runner.git_output_bounded(repo, &["cat-file", "-t", &object], 16) else {
        return false;
    };
    if kind.trim() != "blob" {
        return false;
    }
    let Ok(reviewed) =
        runner.git_output_bounded(repo, &["cat-file", "blob", &object], MAX_SOURCE_BYTES)
    else {
        return false;
    };
    let mut current = Vec::new();
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let Ok(file) = options.open(repo.join(path)) else {
        return false;
    };
    use std::io::Read as _;
    if file
        .take(MAX_SOURCE_BYTES + 1)
        .read_to_end(&mut current)
        .is_err()
        || current.len() as u64 > MAX_SOURCE_BYTES
    {
        return false;
    }
    if !git_visible_delta(repo, runner, head, path) {
        return false;
    }
    super::source_tokens::has_non_test_token_delta(reviewed.as_bytes(), &current)
}

fn git_visible_delta(repo: &Path, runner: &Runner, head: &str, path: &str) -> bool {
    let Ok(changed) = runner.git_output_bounded(
        repo,
        &["diff", "--name-only", "-z", head, "--", path],
        MAX_REQUIRED_SOURCE_PATH_BYTES as u64 + 1,
    ) else {
        return false;
    };
    changed.split('\0').any(|candidate| candidate == path)
}
