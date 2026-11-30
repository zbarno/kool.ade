use super::*;

#[test]
fn custom_readiness_uses_only_a_declared_approved_recipe_in_the_workspace() {
    let mut manifest = manifest();
    let mut probe_recipe = recipe();
    probe_recipe.recipe_id = "probe-web".into();
    probe_recipe.working_directory_relative = "tools".into();
    probe_recipe.executable_id = "python3".into();
    probe_recipe.argv = vec!["runtime_probe.py".into()];
    manifest.recipes.push(probe_recipe);
    let probe = crate::project_runtime::ReadinessProbeV1::CustomApprovedProbe {
        recipe_id: "probe-web".into(),
    };
    let command = readiness_command(&manifest, &manifest.candidate_targets[0], &probe).unwrap();
    assert!(command.contains("cd 'tools' && 'python3' 'runtime_probe.py'"));
}

#[test]
fn process_probe_must_match_the_approved_start_executable() {
    let manifest = manifest();
    let probe = crate::project_runtime::ReadinessProbeV1::ProcessAlive {
        executable_id: "node".into(),
    };
    assert!(readiness_command(&manifest, &manifest.candidate_targets[0], &probe).is_err());
}

// Exercise the generated Start program in a POSIX shell. A string assertion
// cannot show whether a spawned process exits before the probe accepts it.
// The two bounded fixtures need only sh and sleep and take about one second.
#[cfg(unix)]
#[test]
fn process_readiness_requires_the_launched_executable_to_survive_startup() {
    let mut manifest = manifest();
    let start = &mut manifest.recipes[0];
    start.working_directory_relative = ".".into();
    start.executable_id = "sleep".into();
    let probe = crate::project_runtime::ReadinessProbeV1::ProcessAlive {
        executable_id: start.executable_id.clone(),
    };

    for (duration, expected_code) in [("0.1", 71), ("2", 0)] {
        manifest.recipes[0].argv = vec![duration.into()];
        let script = start_script(
            &manifest,
            &manifest.candidate_targets[0],
            &manifest.recipes[0],
            &probe,
        )
        .unwrap();
        let output = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(expected_code), "{output:?}");
    }
}

// Run the app-owned Start wrapper through a POSIX shell. Text matching alone
// cannot prove that the launcher receives separate arguments and cleared
// display variables. A local fake Xvfb launcher needs no Docker or real display.
#[cfg(unix)]
#[test]
fn private_display_start_clears_inherited_display_and_checks_the_inner_process() {
    use crate::project_runtime::{AppSurface, NetworkRequirement, ReadinessProbeV1};

    let fixture = tempfile::tempdir().unwrap();
    let wrapper = fixture.path().join("xvfb-wrapper.sh");
    std::fs::write(
        &wrapper,
        r#"set -eu
test -z "${DISPLAY+x}${WAYLAND_DISPLAY+x}${WAYLAND_SOCKET+x}${XAUTHORITY+x}"
test "$1" = '--auto-servernum'
test "$2" = '--server-args=-screen 0 1440x900x24 -nolisten tcp'
shift 2
exec "$@"
"#,
    )
    .unwrap();

    let mut manifest = manifest();
    manifest.recipes[0].working_directory_relative = ".".into();
    manifest.recipes[0].executable_id = "sleep".into();
    let probe = ReadinessProbeV1::PrivateDisplayProcessAlive {
        executable_id: "sleep".into(),
    };
    let target = &mut manifest.candidate_targets[0];
    target.app_surface = AppSurface::LinuxDesktop;

    for (duration, expected_code) in [("0.1", 71), ("2", 0)] {
        manifest.recipes[0].argv = vec![duration.into()];
        let script = start_script(
            &manifest,
            &manifest.candidate_targets[0],
            &manifest.recipes[0],
            &probe,
        )
        .unwrap();
        assert!(script.contains("\n'/usr/bin/xvfb-run' "));
        let script = script.replacen("'/usr/bin/xvfb-run'", "/bin/sh \"$TEST_XVFB_WRAPPER\"", 1);
        let output = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .env("TEST_XVFB_WRAPPER", &wrapper)
            .env("DISPLAY", ":42")
            .env("WAYLAND_DISPLAY", "wayland-42")
            .env("WAYLAND_SOCKET", "42")
            .env("XAUTHORITY", "/synthetic/host-authority")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(expected_code), "{output:?}");
    }

    manifest.recipes[0].network_requirement = NetworkRequirement::ApprovedServicePorts;
    assert!(
        start_script(
            &manifest,
            &manifest.candidate_targets[0],
            &manifest.recipes[0],
            &probe
        )
        .is_err()
    );
}

#[test]
fn go_http_readiness_builds_an_app_owned_stdlib_probe_before_start() {
    let mut manifest = manifest();
    manifest.recipes[0].executable_id = "go".into();
    manifest.recipes[0].prerequisite_tool_ids = vec!["go".into()];
    manifest.recipes[0].argv = vec!["$(touch /tmp/host)".into(), "it's quoted".into()];
    let probe = crate::project_runtime::ReadinessProbeV1::HttpOnApprovedPort {
        port: 8080,
        path: "/health".into(),
        expected_status: 204,
    };

    let setup = readiness_setup_command(&manifest, &manifest.candidate_targets[0], &probe).unwrap();
    assert!(readiness_command(&manifest, &manifest.candidate_targets[0], &probe).is_err());
    let script = start_script(
        &manifest,
        &manifest.candidate_targets[0],
        &manifest.recipes[0],
        &probe,
    )
    .unwrap();

    assert!(setup.contains("printf '%s'"));
    assert!(setup.contains("'go' 'build' '-trimpath'"));
    assert!(setup.contains("func createMemfd"));
    assert!(setup.contains("case \"amd64\":"));
    assert!(setup.contains("case \"arm64\":"));
    assert!(setup.contains("F_SEAL_WRITE"));
    let normalized_setup = setup.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(normalized_setup.contains("prSetDumpable = 4"));
    assert!(setup.contains("syscall.Syscall6(syscall.SYS_PRCTL, prSetDumpable"));
    assert!(setup.contains("PR_GET_DUMPABLE"));
    assert!(script.contains("exec \"$probe_dir/runner\""));
    assert!(script.contains("probe_dir='/run/koolade-runtime-qa/runner-'$$"));
    assert!(script.contains("umask 077"));
    assert!(script.contains("GOTMPDIR=/run/koolade-runtime-qa"));
    assert!(!script.contains("/workspace/.koolade-runtime-qa-"));
    assert!(script.contains("syscall.Exec(\"/proc/self/fd/\""));
    assert!(script.contains("syscall.Wait4(process.Pid"));
    assert!(script.contains("'$(touch /tmp/host)'"));
    assert!(script.contains("'it'\\''s quoted'"));
    let build = script.find("'go' 'build'").unwrap();
    let launch = script.find("exec \"$probe_dir/runner\"").unwrap();
    assert!(
        build < launch,
        "trusted runner is built before project startup"
    );
    assert!(script.contains("approved Go readiness runner build failed"));
    assert!(script.contains("exit 72"));
}
