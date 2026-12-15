use crate::harness::{
    DependencyAuthorizationSource, DependencyDecision, DependencyPreparationStatus,
    DependencyRequest, DependencyRequestStatus,
};

pub(super) fn valid_manifest_approval(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(super) fn validate_automatic_selection(
    selection: Option<&str>,
    selected_task: Option<&str>,
    approved_manifest: Option<&str>,
) -> anyhow::Result<()> {
    if approved_manifest.is_some() {
        anyhow::ensure!(
            selection.is_some_and(|value| !value.is_empty()) && selected_task.is_some(),
            "Automatic manifest approval requires the task and request selectors"
        );
    }
    Ok(())
}

pub(super) fn automatic_restore_is_approved(request: &DependencyRequest) -> bool {
    request.decision == DependencyDecision::AutoAuthorize
        && request.status == DependencyRequestStatus::Prepared
        && request.need.introduced_packages.is_empty()
        && crate::harness::dependency_decision_allowed(
            &request.need,
            DependencyDecision::AutoAuthorize,
        )
        && request.preparation.as_ref().is_some_and(|preparation| {
            matches!(
                preparation.status,
                Some(
                    DependencyPreparationStatus::Prepared
                        | DependencyPreparationStatus::AlreadyAvailable
                )
            ) && preparation.authorization_source == Some(DependencyAuthorizationSource::Automatic)
        })
}

pub(super) fn manifest_matches_reference(
    reference: &crate::execution::contract::DependencyCacheRefV1,
    approved_manifest: &str,
) -> bool {
    reference.manifest_sha256 == approved_manifest
}
