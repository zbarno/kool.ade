use crate::{project_runtime::AppSurface, ui::task_detail::RuntimeRecipeInput};

use super::Draft;

pub(super) fn fill(draft: &mut Draft, binary_name: &str) {
    if binary_name.starts_with('-') || binary_name == "examples" {
        return;
    }
    draft.surface = AppSurface::LinuxDesktop;
    draft.root = ".".into();
    draft.artifact_paths = format!("target/debug/{binary_name}");
    draft.build = RuntimeRecipeInput {
        executable_id: "cargo".into(),
        argv_lines: format!(
            "--config\nprofile.dev.debug=0\n--config\nprofile.dev.incremental=false\n--config\nbuild.build-dir=\"/run/koolade-runtime-qa/cargo-build\"\nbuild\n--bin\n{binary_name}\n--locked\n--offline\n-j1\n--target-dir\ntarget"
        ),
        additional_build_output_paths_lines: format!(
            "target/CACHEDIR.TAG\ntarget/debug/.cargo-lock\ntarget/debug/.cargo-artifact-lock\ntarget/debug/{binary_name}.d\ntarget/debug/examples"
        ),
        ..Default::default()
    };
    draft.test = RuntimeRecipeInput {
        executable_id: "cargo".into(),
        argv_lines: "--config\nprofile.test.debug=0\n--config\nprofile.test.incremental=false\ntest\n--lib\n--locked\n--offline\n-j1\n--target-dir\n/run/koolade-runtime-qa/cargo-test".into(),
        ..Default::default()
    };
    draft.start = RuntimeRecipeInput {
        executable_id: format!("target/debug/{binary_name}"),
        ..Default::default()
    };
}
