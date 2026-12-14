use std::{fs, fs::File, path::Path};

use super::worker::{self, RunLockError};

pub(crate) fn acquire_reportless_run_lock(root: &Path, run_id: &str) -> Result<File, String> {
    let run_dir = root.join(run_id);
    let lock_path = run_dir.join("worker.lock");
    let lock = worker::acquire_run_lock(&lock_path).map_err(|error| match error {
        RunLockError::ActiveWorker => {
            "Runtime QA recovery is blocked because this run still has an active worker.".into()
        }
        RunLockError::Failed(reason) => reason,
    })?;
    for name in ["result.json", "evidence.json"] {
        match fs::symlink_metadata(run_dir.join(name)) {
            Ok(_) => {
                return Err(format!(
                    "Runtime QA recovery is unavailable because {name} already exists."
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "Runtime QA recovery could not inspect {name}: {error}"
                ));
            }
        }
    }
    Ok(lock)
}
