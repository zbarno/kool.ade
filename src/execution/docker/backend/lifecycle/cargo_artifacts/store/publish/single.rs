use super::super::validation::{digest_with_guard, validate_input};
use super::super::{CargoArtifactKeyV1, CargoArtifactStore};
#[cfg(test)]
use sha2::{Digest, Sha256};

impl CargoArtifactStore {
    #[cfg(test)]
    pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn put_dependency_with_guard(
        &self,
        key: &CargoArtifactKeyV1,
        archive: &[u8],
        guard: impl Fn() -> bool,
    ) -> anyhow::Result<()> {
        self.put_dependency_with_guards(key, archive, &guard, &guard)
    }

    pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn put_dependency_with_guards(
        &self,
        key: &CargoArtifactKeyV1,
        archive: &[u8],
        full_guard: &impl Fn() -> bool,
        poll_guard: &impl Fn() -> bool,
    ) -> anyhow::Result<()> {
        let guards = super::super::PublicationGuards {
            full: full_guard,
            poll: poll_guard,
        };
        validate_input(archive, &guards)?;
        let id = key.dependency_id()?;
        let digest = digest_with_guard(archive, &guards)?;
        anyhow::ensure!(
            guards.verify(),
            "Cargo artifact publication authorization expired"
        );
        let lock = self.lock()?;
        anyhow::ensure!(
            guards.verify(),
            "Cargo artifact publication authorization expired"
        );
        let result = self.put_validated_locked_with_guards(&id, archive, &digest, &guards);
        let _ = fs2::FileExt::unlock(&lock);
        result
    }

    #[cfg(test)]
    pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn put(
        &self,
        key: &CargoArtifactKeyV1,
        archive: &[u8],
    ) -> anyhow::Result<()> {
        let guard = || true;
        let guards = super::super::PublicationGuards {
            full: &guard,
            poll: &guard,
        };
        validate_input(archive, &guards)?;
        let id = key.id()?;
        let digest = format!("{:x}", Sha256::digest(archive));
        let lock = self.lock()?;
        let result = self.put_validated_locked_with_guards(&id, archive, &digest, &guards);
        let _ = fs2::FileExt::unlock(&lock);
        result
    }
}
