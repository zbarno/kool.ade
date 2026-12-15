use super::super::Runner;
use std::path::Path;

impl Runner {
    pub(in crate::core::implementation) fn check_storage(&self, path: &Path) -> anyhow::Result<()> {
        #[cfg(not(unix))]
        let _ = path;

        #[cfg(unix)]
        {
            let existing = path
                .ancestors()
                .find(|candidate| candidate.is_dir())
                .ok_or_else(|| {
                    anyhow::anyhow!("Cannot locate filesystem for {}", path.display())
                })?;
            let output = self.command(existing, "df", &["-Pk", "."])?;
            let available = output
                .lines()
                .last()
                .and_then(|line| line.split_whitespace().nth(3))
                .and_then(|value| value.parse::<u64>().ok())
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "Cannot determine available disk space for {}",
                        path.display()
                    )
                })?;
            anyhow::ensure!(
                available >= 1024 * 1024,
                "Insufficient disk space at {}: {} MiB available; at least 1 GiB is required to start implementation or verification. Free rebuildable build caches, then Resume implementation. Existing work is preserved.",
                path.display(),
                available / 1024
            );
        }
        Ok(())
    }
}
