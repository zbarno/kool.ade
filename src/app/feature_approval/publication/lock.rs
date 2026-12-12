//! Cross-process exclusion for stage, renewal, and publication of one feature.
use std::{
    fs::OpenOptions,
    path::{Path, PathBuf},
};

use fs2::FileExt;

pub(super) struct FeaturePublicationLock(std::fs::File);

impl FeaturePublicationLock {
    pub(super) fn acquire(planning_root: &Path, feature_uid: &str) -> anyhow::Result<Self> {
        anyhow::ensure!(
            uuid::Uuid::parse_str(feature_uid).is_ok(),
            "feature UID is invalid for publication locking"
        );
        let directory = lock_directory_for(planning_root)?;
        std::fs::create_dir_all(&directory)?;
        let path = directory.join(format!("{feature_uid}.lock"));
        let mut options = OpenOptions::new();
        options.create(true).truncate(false).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(path)?;
        file.try_lock_exclusive().map_err(|error| {
            anyhow::anyhow!("feature publication is already in progress: {error}")
        })?;
        Ok(Self(file))
    }
}

fn lock_directory_for(planning_root: &Path) -> anyhow::Result<PathBuf> {
    use sha2::Digest;
    let canonical = planning_root.canonicalize()?;
    let identity = format!(
        "{:x}",
        sha2::Sha256::digest(canonical.as_os_str().to_string_lossy().as_bytes())
    );
    let parent = canonical
        .parent()
        .ok_or_else(|| anyhow::anyhow!("private planning root has no parent directory"))?;
    Ok(parent.join(".koolade-publication-locks").join(identity))
}

impl Drop for FeaturePublicationLock {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.0);
    }
}

#[cfg(test)]
pub(crate) fn assert_held_in_another_process(planning_root: &Path, feature_uid: &str) {
    tests::run_worker(planning_root, feature_uid, true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    const FIRST_UID: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    const SECOND_UID: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";

    /// Production boundary: stage, renew, and publication share this
    /// cross-process lock. Separate test processes prove the OS advisory lock
    /// excludes competing writers while allowing unrelated feature work; a
    /// same-process mutex test would not cover that boundary. No network,
    /// Docker, or SSH; setup cost is low.
    #[test]
    fn feature_lock_excludes_competing_processes_without_blocking_other_features() {
        let root = std::env::temp_dir().join(format!(
            "koolade-feature-publication-lock-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let held = FeaturePublicationLock::acquire(&root, FIRST_UID).unwrap();
        run_worker(&root, FIRST_UID, true);
        run_worker(&root, SECOND_UID, false);
        drop(held);
        run_worker(&root, FIRST_UID, false);
        std::fs::remove_dir_all(lock_directory_for(&root).unwrap()).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn lock_worker_process() {
        let Ok(root) = std::env::var("KOOLADE_PUBLICATION_LOCK_TEST_ROOT") else {
            return;
        };
        let uid = std::env::var("KOOLADE_PUBLICATION_LOCK_TEST_UID").unwrap();
        let blocked = std::env::var("KOOLADE_PUBLICATION_LOCK_TEST_BLOCKED").unwrap() == "true";
        let result = FeaturePublicationLock::acquire(Path::new(&root), &uid);
        if blocked {
            assert!(result.is_err());
        } else {
            assert!(result.is_ok());
        }
        std::fs::write(
            std::env::var("KOOLADE_PUBLICATION_LOCK_TEST_MARKER").unwrap(),
            "worker-ran",
        )
        .unwrap();
    }

    pub(super) fn run_worker(root: &Path, uid: &str, blocked: bool) {
        let marker = root.join(format!("worker-{uid}-{}", uuid::Uuid::new_v4()));
        let output = Command::new(std::env::current_exe().unwrap())
            .arg("lock_worker_process")
            .env("KOOLADE_PUBLICATION_LOCK_TEST_ROOT", root)
            .env("KOOLADE_PUBLICATION_LOCK_TEST_UID", uid)
            .env("KOOLADE_PUBLICATION_LOCK_TEST_BLOCKED", blocked.to_string())
            .env("KOOLADE_PUBLICATION_LOCK_TEST_MARKER", &marker)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "worker process failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(std::fs::read_to_string(marker).unwrap(), "worker-ran");
    }
}
