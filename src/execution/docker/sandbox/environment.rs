use super::super::images::{RuntimeProfile, SelectedImage};
use crate::execution::contract::{DependencyCacheEcosystemV1, ExecutionRequestV1};

pub(super) fn variables(
    request: &ExecutionRequestV1,
    image: &SelectedImage,
    staged_rust_target: bool,
    staged_rust_nextest: bool,
    staged_rust_doc: bool,
) -> Vec<String> {
    let mut environment = vec![
        "HOME=/home/executor".into(),
        "CI=true".into(),
        "LANG=C".into(),
        "TZ=UTC".into(),
        "PIP_CONFIG_FILE=/dev/null".into(),
        "PIP_NO_INDEX=1".into(),
        "PIP_FIND_LINKS=/home/executor/.cache/koolade/pip/wheels".into(),
        "GIT_CONFIG_COUNT=1".into(),
        "GIT_CONFIG_KEY_0=safe.directory".into(),
        "GIT_CONFIG_VALUE_0=/workspace".into(),
    ];
    if image.profile == RuntimeProfile::Rust {
        // The approved Rust image sets CARGO_HOME to /usr/local/cargo. Broker
        // snapshots are staged under the executor's private home instead.
        environment.push("CARGO_HOME=/home/executor/.cargo".into());
        // Cargo must use only the broker-staged cache inside the isolated
        // implementation container. The broker retains its policy-controlled
        // network path for preparing that cache.
        environment.push("CARGO_NET_OFFLINE=true".into());
    }
    if staged_rust_target {
        environment.extend([
            "CARGO_PROFILE_DEV_DEBUG=0".into(),
            "CARGO_PROFILE_TEST_DEBUG=0".into(),
            format!(
                "CARGO_INCREMENTAL={}",
                u8::from(super::incremental_profile(
                    request.mode,
                    request.resource_budget.memory_bytes
                ))
            ),
        ]);
        let jobs = if request.mode == crate::execution::contract::ExecutionModeV1::Verification
            || (request.mode == crate::execution::contract::ExecutionModeV1::Implementation
                && request.resource_budget.memory_bytes <= 8 * 1024 * 1024 * 1024)
        {
            1
        } else {
            2
        };
        environment.push(format!("CARGO_BUILD_JOBS={jobs}"));
        environment.push("CARGO_TARGET_DIR=/run/koolade-runtime-qa/cargo-target".into());
    }
    if staged_rust_nextest {
        environment.push("TMPDIR=/t".into());
    } else if staged_rust_doc {
        environment.push("TMPDIR=/run/koolade-runtime-qa".into());
    }
    if image.profile == RuntimeProfile::Go {
        // /tmp intentionally stays noexec. Go creates temporary test and run
        // binaries here and removes them when the command finishes.
        environment.push("GOTMPDIR=/workspace".into());
    }
    if request
        .dependency_cache_refs
        .iter()
        .any(|cache_ref| cache_ref.ecosystem == DependencyCacheEcosystemV1::Go)
    {
        environment.extend([
            "GOPATH=/home/executor/go".into(),
            "GOMODCACHE=/home/executor/go/pkg/mod".into(),
            "GOPROXY=off".into(),
            "GOSUMDB=off".into(),
            "GOTOOLCHAIN=local".into(),
            "GOENV=off".into(),
            "GOWORK=off".into(),
            "GOPRIVATE=".into(),
            "GONOPROXY=".into(),
            "GONOSUMDB=".into(),
            "GOINSECURE=".into(),
        ]);
    }
    environment
}
