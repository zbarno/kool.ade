//! Explicitly consented feature-document publication.

#[path = "publication/generation.rs"]
mod generation;
pub(crate) use generation::generation_blocker;

#[path = "publication/lock.rs"]
mod lock;

#[path = "publication/model.rs"]
mod model;
#[path = "publication/navigation.rs"]
mod navigation;
#[path = "publication/publish.rs"]
mod publish;
#[path = "publication/renewal.rs"]
mod renewal;
#[path = "publication/simulate.rs"]
mod simulate;
#[path = "publication/stage.rs"]
mod stage;
#[path = "publication/supplemental.rs"]
mod supplemental;
#[path = "publication/validation.rs"]
mod validation;

pub(super) use model::{
    FeaturePublicationReceipt, PendingFeaturePublication, document_path, paths,
};
pub(super) use navigation::{add_navigation_entry, add_navigation_link};
pub(crate) use publish::publish;
#[cfg(test)]
pub(crate) use publish::publish_document_set_with_test_injection;
#[cfg(test)]
pub(crate) use publish::publish_with_test_injection;
pub(crate) use renewal::{preview as renewal_preview, renew as renew_consent};
#[cfg(test)]
pub(crate) use simulate::simulate_merged_feature;
pub(crate) use stage::stage;
pub(crate) use validation::pin_is_published;
pub(super) use validation::{
    reviewed_snapshot, sha256, validate_identity, validate_pending_changes,
};

pub(crate) fn has_pending(
    store: &crate::artifacts::planning_store::PlanningStore,
    feature_uid: &str,
    snapshot_hash: &str,
) -> bool {
    let (_, pending_path) = paths(feature_uid, snapshot_hash);
    store.read(&pending_path).is_ok()
}

#[cfg(test)]
pub(crate) fn assert_publication_lock_held_in_another_process(
    planning_root: &std::path::Path,
    feature_uid: &str,
) {
    lock::assert_held_in_another_process(planning_root, feature_uid);
}

#[cfg(test)]
#[path = "publication_tests.rs"]
mod tests;
