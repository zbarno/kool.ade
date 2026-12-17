use super::*;
use sha2::{Digest, Sha256};
use std::fs;

impl DependencyCacheSnapshotStore {
    pub(super) fn write_receipt(
        &self,
        task_id: &str,
        project_id: &str,
        need: &DependencyNeed,
        state: ReceiptState,
        expected_revision: Option<u64>,
    ) -> anyhow::Result<Option<u64>> {
        let lock = self.lock_store()?;
        let directory = self.receipt_directory()?;
        let path = self.receipt_path(task_id, project_id, need)?;
        let current = self.read_receipt(task_id, project_id, need)?;
        let generation = self.read_receipt_generation()?;
        let current_revision = current.as_ref().map_or(0, |receipt| receipt.revision);
        if expected_revision.is_some_and(|expected| expected != current_revision) {
            fs2::FileExt::unlock(&lock)?;
            return Ok(None);
        }
        let next_revision = generation
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("dependency receipt revision is exhausted"))?;
        if !path.exists() && fs::read_dir(&directory)?.count() >= MAX_RECEIPTS {
            anyhow::bail!("dependency receipt retention is full; denial was not recorded");
        }
        self.write_receipt_generation(next_revision)?;
        let receipt = ReceiptFile {
            schema_version: 1,
            revision: next_revision,
            task_id: task_id.to_owned(),
            project_id: project_id.to_owned(),
            scope: RestoreScope::from(need),
            state,
        };
        let bytes = serde_json::to_vec(&receipt)?;
        anyhow::ensure!(
            bytes.len() <= MAX_RECEIPT_BYTES,
            "dependency receipt is too large"
        );
        crate::artifacts::atomic_write_bytes(&path, &bytes)?;
        set_private_permissions(&path)?;
        fs2::FileExt::unlock(&lock)?;
        Ok(Some(next_revision))
    }

    pub(super) fn read_receipt(
        &self,
        task_id: &str,
        project_id: &str,
        need: &DependencyNeed,
    ) -> anyhow::Result<Option<ReceiptFile>> {
        let directory = self.receipt_directory()?;
        validate_receipt_directory(&directory)?;
        let path = self.receipt_path(task_id, project_id, need)?;
        let bytes = match read_regular_file(&path, MAX_RECEIPT_BYTES) {
            Ok(bytes) => bytes,
            Err(error) if error_chain_not_found(&error) => return Ok(None),
            Err(error) => return Err(error),
        };
        let receipt: ReceiptFile = serde_json::from_slice(&bytes)?;
        anyhow::ensure!(
            receipt.schema_version == 1
                && receipt.task_id == task_id
                && receipt.project_id == project_id
                && receipt.scope == RestoreScope::from(need),
            "dependency restore receipt scope does not match the current request"
        );
        Ok(Some(receipt))
    }

    fn receipt_directory(&self) -> anyhow::Result<PathBuf> {
        self.ensure_private_root()?;
        let directory = self.root.join("receipts");
        match fs::create_dir(&directory) {
            Ok(()) => set_private_permissions(&directory)?,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                ensure_real_directory(&directory)?;
                set_private_permissions(&directory)?;
            }
            Err(error) => return Err(error.into()),
        }
        Ok(directory)
    }

    fn receipt_path(
        &self,
        task_id: &str,
        project_id: &str,
        need: &DependencyNeed,
    ) -> anyhow::Result<PathBuf> {
        let identity = serde_json::to_vec(&(task_id, project_id, RestoreScope::from(need)))?;
        let name = format!("{:x}.json", Sha256::digest(identity));
        Ok(self.root.join("receipts").join(name))
    }

    pub(super) fn read_receipt_generation(&self) -> anyhow::Result<u64> {
        let path = self.root.join(".receipt-generation");
        let bytes = match read_regular_file(&path, 8) {
            Ok(bytes) => bytes,
            Err(error) if error_chain_not_found(&error) => {
                let directory = self.receipt_directory()?;
                validate_receipt_directory(&directory)?;
                let mut generation = 0;
                for entry in fs::read_dir(directory)? {
                    let bytes = read_regular_file(&entry?.path(), MAX_RECEIPT_BYTES)?;
                    let receipt: ReceiptFile = serde_json::from_slice(&bytes)?;
                    generation = generation.max(receipt.revision);
                }
                return Ok(generation);
            }
            Err(error) => return Err(error),
        };
        let bytes: [u8; 8] = bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("dependency receipt generation is invalid"))?;
        Ok(u64::from_be_bytes(bytes))
    }

    fn write_receipt_generation(&self, generation: u64) -> anyhow::Result<()> {
        let path = self.root.join(".receipt-generation");
        crate::artifacts::atomic_write_bytes(&path, &generation.to_be_bytes())?;
        set_private_permissions(&path)?;
        Ok(())
    }
}

pub(in crate::execution::dependency_cache_store) fn validate_receipt_directory(
    directory: &std::path::Path,
) -> anyhow::Result<()> {
    ensure_real_directory(directory)?;
    let mut count = 0usize;
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let metadata = fs::symlink_metadata(entry.path())?;
        anyhow::ensure!(
            entry.file_name().to_string_lossy().ends_with(".json")
                && metadata.is_file()
                && !metadata.file_type().is_symlink()
                && metadata.len() <= MAX_RECEIPT_BYTES as u64,
            "dependency receipt directory contains an invalid entry"
        );
        count += 1;
    }
    anyhow::ensure!(
        count <= MAX_RECEIPTS,
        "dependency receipt count exceeds its limit"
    );
    Ok(())
}
