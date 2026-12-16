use super::super::validation::{digest_with_guard, validate_input};
use super::super::{CargoArtifactKeyV1, CargoArtifactStore, PublicationGuards};
use super::PublicationOptions;

impl CargoArtifactStore {
    #[cfg(test)]
    pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn put_pair(
        &self,
        key: &CargoArtifactKeyV1,
        archive: &[u8],
    ) -> anyhow::Result<()> {
        self.put_pair_with_guard(key, archive, || true)
    }

    #[cfg(test)]
    pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn put_pair_with_guard(
        &self,
        key: &CargoArtifactKeyV1,
        archive: &[u8],
        guard: impl Fn() -> bool,
    ) -> anyhow::Result<()> {
        self.put_pair_with_guard_and_space(key, archive, guard, || {
            fs2::available_space(&self.root).map_err(Into::into)
        })
    }

    #[cfg(test)]
    pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn put_pair_with_guard_and_space(
        &self,
        key: &CargoArtifactKeyV1,
        archive: &[u8],
        guard: impl Fn() -> bool,
        available_space: impl Fn() -> anyhow::Result<u64>,
    ) -> anyhow::Result<()> {
        let guards = PublicationGuards {
            full: &guard,
            poll: &guard,
        };
        self.put_pair_with_guards_and_space(key, archive, &guards, available_space)
    }

    pub(in crate::execution::docker::backend::lifecycle::cargo_artifacts) fn put_pair_with_guards(
        &self,
        key: &CargoArtifactKeyV1,
        archive: &[u8],
        full_guard: impl Fn() -> bool,
        poll_guard: impl Fn() -> bool,
    ) -> anyhow::Result<()> {
        let guards = PublicationGuards {
            full: &full_guard,
            poll: &poll_guard,
        };
        self.put_pair_with_guards_and_space(key, archive, &guards, || {
            fs2::available_space(&self.root).map_err(Into::into)
        })
    }

    fn put_pair_with_guards_and_space(
        &self,
        key: &CargoArtifactKeyV1,
        archive: &[u8],
        guards: &PublicationGuards<'_>,
        available_space: impl Fn() -> anyhow::Result<u64>,
    ) -> anyhow::Result<()> {
        validate_input(archive, guards)?;
        let exact = key.id()?;
        let dependency = key.dependency_id()?;
        let digest = digest_with_guard(archive, guards)?;
        let object = format!("{dependency}-{exact}-{digest}");
        anyhow::ensure!(
            guards.verify(),
            "Cargo artifact publication authorization expired"
        );
        let lock = self.lock()?;
        anyhow::ensure!(
            guards.verify(),
            "Cargo artifact publication authorization expired"
        );
        let result = self
            .put_validated_locked_with_space(
                &exact,
                archive,
                &digest,
                guards,
                PublicationOptions {
                    available_space: &available_space,
                    object: Some(&object),
                    scope: &dependency,
                    producer: Some(&exact),
                    protected_entry: None,
                    recover: true,
                },
            )
            .and_then(|_| {
                self.put_validated_locked_with_space(
                    &dependency,
                    archive,
                    &digest,
                    guards,
                    PublicationOptions {
                        available_space: &available_space,
                        object: Some(&object),
                        scope: &dependency,
                        producer: None,
                        protected_entry: Some(&exact),
                        recover: false,
                    },
                )
            });
        if result.is_ok() && guards.verify() {
            self.collect_orphan_objects_with_guards(guards)?;
        }
        let _ = fs2::FileExt::unlock(&lock);
        result
    }
}
