use super::super::super::images::RuntimeProfile;
use crate::execution::{
    contract::{ExecutionModeV1, ExecutionRequestV1},
    docker::images::SelectedImage,
};

pub(super) fn is_eligible(request: &ExecutionRequestV1, image: &SelectedImage) -> bool {
    // Five percent rounds to zero below twenty pages; keep those budgets on
    // the ordinary five-way split so every mount retains usable capacity.
    request.mode == ExecutionModeV1::Implementation
        && image.profile == RuntimeProfile::Rust
        && request.argv == ["sh", "-s"]
        && request.stdin.as_deref() == Some("cargo fetch --locked --offline")
        && request.policy.approved_recipe_command().is_none()
        && request.policy.workspace_write_scope().is_none()
        && !request.private_files_attached
        && request.resource_budget.temporary_disk_bytes / 65_536 >= 20
}

pub(super) fn mount_sizes(budget: u64) -> [u64; 5] {
    const PAGE: u64 = 65_536;
    let pages = budget / PAGE;
    [25, 5, 5, 60, 5].map(|percent| pages * percent / 100 * PAGE)
}
