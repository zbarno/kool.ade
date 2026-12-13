use super::verified_preparation_status;
use crate::harness::{DependencyPreparationStatus, PackageEcosystem};

#[test]
fn verified_cargo_cache_hit_and_fresh_preparation_are_successful() {
    assert!(verified_preparation_status(
        Some(DependencyPreparationStatus::AlreadyAvailable),
        PackageEcosystem::Cargo
    ));
    assert!(verified_preparation_status(
        Some(DependencyPreparationStatus::Prepared),
        PackageEcosystem::Npm
    ));
}

#[test]
fn cache_hit_status_is_not_success_for_other_ecosystems() {
    assert!(!verified_preparation_status(
        Some(DependencyPreparationStatus::AlreadyAvailable),
        PackageEcosystem::Npm
    ));
    assert!(!verified_preparation_status(
        Some(DependencyPreparationStatus::AlreadyAvailable),
        PackageEcosystem::Go
    ));
}

#[test]
fn unsuccessful_or_missing_preparation_is_rejected() {
    assert!(!verified_preparation_status(None, PackageEcosystem::Cargo));
    assert!(!verified_preparation_status(
        Some(DependencyPreparationStatus::AuthorizationRequired),
        PackageEcosystem::Cargo
    ));
    assert!(!verified_preparation_status(
        Some(DependencyPreparationStatus::IntegrityFailure),
        PackageEcosystem::Cargo
    ));
}
