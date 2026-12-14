use crate::{project_runtime::AppSurface, ui::task_detail::RuntimeRecipeInput};

use super::Draft;

pub(super) fn fill(draft: &mut Draft, binary_name: &str, test_filter: Option<&str>) {
    if binary_name.starts_with('-') || binary_name == "examples" {
        return;
    }
    if test_filter.is_some_and(|filter| !valid_test_filter(filter)) {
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
        argv_lines: format!(
            "--config\nprofile.test.debug=0\n--config\nprofile.test.incremental=false\n--config\nbuild.target-dir=\"/run/koolade-runtime-qa/cargo-test\"\ntest\n--lib{}\n--locked\n--offline\n-j1",
            test_filter.map_or_else(String::new, |filter| format!("\n{filter}"))
        ),
        ..Default::default()
    };
    draft.start = RuntimeRecipeInput {
        executable_id: format!("target/debug/{binary_name}"),
        ..Default::default()
    };
}

pub(super) fn valid_test_filter(filter: &str) -> bool {
    !filter.is_empty()
        && filter.split("::").all(|part| {
            let mut bytes = part.bytes();
            bytes
                .next()
                .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
                && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
}
