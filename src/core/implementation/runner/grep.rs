use super::Runner;
use std::path::Path;

impl Runner {
    pub(super) fn git_to_file_allow_no_match(
        &self,
        cwd: &Path,
        args: &[&str],
        output: &Path,
        max_bytes: u64,
    ) -> anyhow::Result<i32> {
        #[cfg(test)]
        super::git_trace::record(args);
        super::large_output::git_to_file_allow_no_match(self, cwd, args, output, max_bytes)
    }

    pub(in crate::core::implementation) fn git_grep_nul_records(
        &self,
        cwd: &Path,
        args: &[&str],
        max_bytes: u64,
    ) -> anyhow::Result<(Vec<String>, bool)> {
        super::nul_records::grep_nul_records(self, cwd, args, max_bytes)
    }
}
