use std::path::Path;

use bollard::models::ContainerCreateBody;

use super::super::{SandboxIdentity, ValidatedWorkspace};
use crate::execution::{
    contract::ExecutionRequestV1,
    docker::{backend::PreparedDerivedImage, images::SelectedImage},
    errors::ExecutionError,
};

pub(crate) fn create_body_with_derived_approval(
    request: &ExecutionRequestV1,
    workspace: &ValidatedWorkspace,
    identity: &SandboxIdentity,
    image: &SelectedImage,
    derived_approval: Option<&PreparedDerivedImage>,
) -> Result<ContainerCreateBody, ExecutionError> {
    create_body_with_private_files(request, workspace, identity, image, derived_approval, None)
}

pub(crate) fn create_body_with_private_files(
    request: &ExecutionRequestV1,
    workspace: &ValidatedWorkspace,
    identity: &SandboxIdentity,
    image: &SelectedImage,
    derived_approval: Option<&PreparedDerivedImage>,
    private_files_root: Option<&Path>,
) -> Result<ContainerCreateBody, ExecutionError> {
    create_body_with_staged_quality_tools(
        request,
        workspace,
        identity,
        image,
        derived_approval,
        private_files_root,
        false,
    )
}

pub(crate) fn create_body_with_staged_quality_tools(
    request: &ExecutionRequestV1,
    workspace: &ValidatedWorkspace,
    identity: &SandboxIdentity,
    image: &SelectedImage,
    derived_approval: Option<&PreparedDerivedImage>,
    private_files_root: Option<&Path>,
    stage_quality_tools: bool,
) -> Result<ContainerCreateBody, ExecutionError> {
    create_body_with_local_verification_swap(
        request,
        workspace,
        identity,
        image,
        derived_approval,
        private_files_root,
        super::LocalBuildOptions {
            stage_quality_tools,
            local_swap: None,
        },
    )
}

pub(crate) fn create_body_with_local_verification_swap(
    request: &ExecutionRequestV1,
    workspace: &ValidatedWorkspace,
    identity: &SandboxIdentity,
    image: &SelectedImage,
    derived_approval: Option<&PreparedDerivedImage>,
    private_files_root: Option<&Path>,
    local_build: super::LocalBuildOptions<'_>,
) -> Result<ContainerCreateBody, ExecutionError> {
    super::create_body_inner(
        request,
        workspace,
        identity,
        image,
        derived_approval,
        private_files_root,
        local_build,
    )
}
