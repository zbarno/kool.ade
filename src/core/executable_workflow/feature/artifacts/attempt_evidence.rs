//! Resolve immutable attempt evidence while retaining access to older workflow journals.
use super::*;

fn path(directory: &str, stem: &str, digest: &str) -> anyhow::Result<String> {
    anyhow::ensure!(
        super::super::super::replay::digest(digest),
        "invalid workflow attempt evidence digest"
    );
    Ok(format!("{directory}/{stem}-{digest}.json"))
}

pub(in crate::core::executable_workflow::feature) fn read(
    store: &PlanningStore,
    directory: &str,
    stem: &str,
    digest: &str,
) -> anyhow::Result<Vec<u8>> {
    let path = path(directory, stem, digest)?;
    let bytes = match super::read(store, &path) {
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound) =>
        {
            super::read(store, &format!("{directory}/{stem}.json"))?
        }
        result => result?,
    };
    anyhow::ensure!(
        format!("{:x}", Sha256::digest(&bytes)) == digest,
        "recorded workflow attempt evidence changed"
    );
    Ok(bytes)
}

#[cfg(target_os = "linux")]
pub(in crate::core::executable_workflow::feature) fn write(
    store: &PlanningStore,
    directory: &str,
    stem: &str,
    bytes: &[u8],
) -> anyhow::Result<String> {
    let digest = format!("{:x}", Sha256::digest(bytes));
    let path = path(directory, stem, &digest)?;
    match store.atomic_create(&path, bytes) {
        Ok(()) => {}
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            anyhow::ensure!(
                super::read(store, &path)? == bytes,
                "saved workflow attempt evidence changed"
            );
        }
        Err(error) => return Err(error.into()),
    }
    Ok(digest)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// Exercises storage of two attempts and a legacy singleton side by side.
    /// Uses a disposable private planning store with no worker or provider.
    #[test]
    fn qa_attempt_evidence_reopens_distinct_results_and_legacy_records() {
        let directory = tempfile::tempdir().unwrap();
        let store = PlanningStore::new(
            Uuid::new_v4(),
            directory.path(),
            crate::artifacts::planning_store::StoreMode::ManagedLocal,
        );
        let root = "qa";
        let stem = "qa_report";
        let legacy = b"legacy report";
        store
            .atomic_create(format!("{root}/{stem}.json"), legacy)
            .unwrap();
        let legacy_digest = format!("{:x}", Sha256::digest(legacy));
        let first = write(&store, root, stem, b"first attempt").unwrap();
        let second = write(&store, root, stem, b"second attempt").unwrap();
        assert_eq!(
            write(&store, root, stem, b"second attempt").unwrap(),
            second
        );
        assert_eq!(read(&store, root, stem, &first).unwrap(), b"first attempt");
        assert_eq!(
            read(&store, root, stem, &second).unwrap(),
            b"second attempt"
        );
        assert_eq!(read(&store, root, stem, &legacy_digest).unwrap(), legacy);
        assert!(read(&store, root, stem, &"0".repeat(64)).is_err());
    }
}
