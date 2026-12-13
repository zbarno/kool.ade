use crate::execution::contract::DependencyCacheEcosystemV1;

pub(super) fn dependency_retry_timeout(
    target_id: &str,
    ecosystem: DependencyCacheEcosystemV1,
    command: &str,
) -> u64 {
    if target_id == "local"
        && ecosystem == DependencyCacheEcosystemV1::Cargo
        && crate::execution::docker::sandbox::uses_bounded_cargo_script(Some(command))
    {
        crate::harness::execution_security::MAX_COMMAND_TIMEOUT_SECONDS
    } else {
        300
    }
}

#[cfg(test)]
mod tests {
    use super::dependency_retry_timeout;
    use crate::execution::contract::DependencyCacheEcosystemV1;

    #[test]
    fn local_cargo_retry_uses_extended_timeout_only_for_bounded_builds() {
        assert_eq!(
            dependency_retry_timeout(
                "local",
                DependencyCacheEcosystemV1::Cargo,
                "cargo test --locked --offline --lib issue_source",
            ),
            crate::harness::execution_security::MAX_COMMAND_TIMEOUT_SECONDS
        );
        assert_eq!(
            dependency_retry_timeout(
                "local",
                DependencyCacheEcosystemV1::Cargo,
                "cargo nextest run --locked --offline --lib issue_intake",
            ),
            crate::harness::execution_security::MAX_COMMAND_TIMEOUT_SECONDS
        );
        for (target, ecosystem, command) in [
            (
                "worker-1",
                DependencyCacheEcosystemV1::Cargo,
                "cargo test --locked --offline --lib issue_source",
            ),
            (
                "local",
                DependencyCacheEcosystemV1::Npm,
                "cargo test --locked --offline --lib issue_source",
            ),
            (
                "local",
                DependencyCacheEcosystemV1::Cargo,
                "cargo test --locked --offline --lib issue_source && echo done",
            ),
        ] {
            assert_eq!(dependency_retry_timeout(target, ecosystem, command), 300);
        }
    }
}
