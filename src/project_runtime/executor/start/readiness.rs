const READINESS_ATTEMPTS: usize = 40;
const PROCESS_ALIVE_MIN_POLLS: usize = 4;

use crate::project_runtime::{
    AppSurface, AppTargetV1, NetworkRequirement, ProjectCapabilityManifestV1, ReadinessProbeV1,
};

mod go_runner;

#[cfg(test)]
pub(super) fn qa_go_start_script(
    start: &crate::project_runtime::ExecutionRecipeV1,
    probe: &crate::project_runtime::ReadinessProbeV1,
) -> anyhow::Result<String> {
    go_runner::start_script(start, probe)
}

pub(super) fn start_script(
    manifest: &ProjectCapabilityManifestV1,
    target: &AppTargetV1,
    start: &crate::project_runtime::ExecutionRecipeV1,
    probe: &crate::project_runtime::ReadinessProbeV1,
) -> anyhow::Result<String> {
    if uses_go_readiness_probe(start)
        && matches!(
            probe,
            crate::project_runtime::ReadinessProbeV1::HttpOnApprovedPort { .. }
                | crate::project_runtime::ReadinessProbeV1::LocalServiceHealth { .. }
        )
    {
        return go_runner::start_script(start, probe);
    }
    let project_root = ".";
    let start_directory = &start.working_directory_relative;
    let start_command = shell_argv(&start.executable_id, &start.argv);
    let mut readiness = readiness_command(manifest, target, probe)?;
    let private_display = matches!(probe, ReadinessProbeV1::PrivateDisplayProcessAlive { .. });
    if matches!(
        probe,
        ReadinessProbeV1::ProcessAlive { .. } | ReadinessProbeV1::PrivateDisplayProcessAlive { .. }
    ) {
        readiness = format!("[ \"$i\" -ge {PROCESS_ALIVE_MIN_POLLS} ] && {readiness}");
    }
    let script = format!(
        "set -u\ncd {} || exit 70\n(cd {} && exec {}) >/dev/null 2>&1 &\npid=$!\ni=0\nwhile [ \"$i\" -lt {READINESS_ATTEMPTS} ]; do\n  if ! kill -0 \"$pid\" 2>/dev/null; then printf '%s\\n' 'start process exited before readiness' >&2; exit 71; fi\n  if {readiness}; then printf '%s\\n' 'readiness probe passed'; exit 0; fi\n  sleep 0.25 || exit 70\n  i=$((i + 1))\ndone\nprintf '%s\\n' 'readiness probe timed out' >&2\nexit 124",
        shell_quote(project_root),
        shell_quote(start_directory),
        start_command,
    );
    if !private_display {
        return Ok(script);
    }
    anyhow::ensure!(
        target.app_surface == AppSurface::LinuxDesktop
            && start.network_requirement == NetworkRequirement::Denied,
        "a private display requires a Linux desktop target with denied networking"
    );
    let argv = [
        "--auto-servernum".into(),
        "--server-args=-screen 0 1440x900x24 -nolisten tcp".into(),
        "/bin/sh".into(),
        "-c".into(),
        script,
    ];
    // Keep the parent shell so xvfb-run can receive the X server readiness signal.
    Ok(format!(
        "unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET XAUTHORITY\n{}\nexit \"$?\"",
        shell_argv("/usr/bin/xvfb-run", &argv)
    ))
}

fn uses_go_readiness_probe(start: &crate::project_runtime::ExecutionRecipeV1) -> bool {
    start.prerequisite_tool_ids.iter().any(|tool| tool == "go")
        && !start
            .prerequisite_tool_ids
            .iter()
            .any(|tool| matches!(tool.as_str(), "node" | "npm" | "python" | "python3"))
}

pub(super) fn readiness_command(
    manifest: &ProjectCapabilityManifestV1,
    target: &AppTargetV1,
    probe: &crate::project_runtime::ReadinessProbeV1,
) -> anyhow::Result<String> {
    match probe {
        ReadinessProbeV1::ProcessAlive { executable_id }
        | ReadinessProbeV1::PrivateDisplayProcessAlive { executable_id } => {
            let start_id = target
                .start_recipe_ref
                .as_deref()
                .and_then(|id| {
                    manifest
                        .recipes
                        .iter()
                        .chain(manifest.user_overrides.iter())
                        .find(|recipe| recipe.recipe_id == id)
                })
                .map(|recipe| recipe.executable_id.as_str());
            anyhow::ensure!(
                start_id == Some(executable_id.as_str()),
                "process readiness probe must identify the approved start executable"
            );
            Ok("kill -0 \"$pid\" 2>/dev/null".into())
        }
        ReadinessProbeV1::HttpOnApprovedPort {
            port,
            path,
            expected_status,
        } => http_readiness_command(manifest, target, *port, path, Some(*expected_status)),
        ReadinessProbeV1::LocalServiceHealth { port, path } => {
            http_readiness_command(manifest, target, *port, path, None)
        }
        ReadinessProbeV1::CustomApprovedProbe { recipe_id } => {
            let recipe = manifest
                .recipes
                .iter()
                .chain(manifest.user_overrides.iter())
                .find(|recipe| recipe.recipe_id.as_str() == recipe_id.as_str())
                .ok_or_else(|| anyhow::anyhow!("custom readiness recipe is missing"))?;
            anyhow::ensure!(
                recipe.is_explicitly_user_approved(),
                "custom readiness recipe requires explicit approval"
            );
            Ok(format!(
                "(cd {} && {}) >/dev/null 2>&1",
                shell_quote(&recipe.working_directory_relative),
                shell_argv(&recipe.executable_id, &recipe.argv)
            ))
        }
        ReadinessProbeV1::WindowVisible { .. } => {
            anyhow::bail!("window readiness requires an approved desktop automation driver")
        }
    }
}

/// Builds an application-owned HTTP probe from a standard-library client in the
/// already selected executor image. No project script or network tool is used.
fn http_readiness_command(
    manifest: &ProjectCapabilityManifestV1,
    target: &AppTargetV1,
    port: u16,
    path: &str,
    expected_status: Option<u16>,
) -> anyhow::Result<String> {
    let start_id = target
        .start_recipe_ref
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("HTTP readiness requires an approved start recipe"))?;
    let start = manifest
        .recipes
        .iter()
        .chain(manifest.user_overrides.iter())
        .find(|recipe| recipe.recipe_id == start_id)
        .ok_or_else(|| anyhow::anyhow!("HTTP readiness start recipe is missing"))?;
    let expected = expected_status.map_or_else(
        || "200 <= status < 400".to_owned(),
        |code| format!("status == {code}"),
    );
    if start
        .prerequisite_tool_ids
        .iter()
        .any(|tool| tool == "node")
    {
        let path = serde_json::to_string(path)?;
        let script = format!(
            "const http=require('node:http');const r=http.get({{host:'127.0.0.1',port:{port},path:{path},timeout:1500}},s=>{{s.resume();process.exit({})}});r.on('timeout',()=>{{r.destroy();process.exit(1)}});r.on('error',()=>process.exit(1));",
            if expected_status.is_some() {
                format!(
                    "s.statusCode === {} ? 0 : 1",
                    expected_status.unwrap_or_default()
                )
            } else {
                "s.statusCode >= 200 && s.statusCode < 400 ? 0 : 1".into()
            }
        );
        return Ok(shell_argv("node", &["-e".into(), script]));
    }
    if start
        .prerequisite_tool_ids
        .iter()
        .any(|tool| matches!(tool.as_str(), "python" | "python3"))
    {
        let path = serde_json::to_string(path)?;
        let script = format!(
            "import http.client,sys; c=http.client.HTTPConnection('127.0.0.1',{port},timeout=1.5); c.request('GET',{path}); status=c.getresponse().status; sys.exit(0 if {expected} else 1)"
        );
        let python_tool = if start
            .prerequisite_tool_ids
            .iter()
            .any(|tool| tool == "python")
        {
            "python"
        } else {
            "python3"
        };
        return Ok(shell_argv(python_tool, &["-c".into(), script]));
    }
    if uses_go_readiness_probe(start) {
        anyhow::bail!("Go HTTP readiness must run through the sealed application-owned launcher")
    }
    anyhow::bail!(
        "HTTP readiness requires the approved start recipe to declare a node, python, python3, or go probe prerequisite"
    )
}

#[cfg(test)]
pub(super) fn readiness_setup_command(
    manifest: &ProjectCapabilityManifestV1,
    target: &AppTargetV1,
    probe: &crate::project_runtime::ReadinessProbeV1,
) -> anyhow::Result<String> {
    let start_id = target
        .start_recipe_ref
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("HTTP readiness requires an approved start recipe"))?;
    let start = manifest
        .recipes
        .iter()
        .chain(manifest.user_overrides.iter())
        .find(|recipe| recipe.recipe_id == start_id)
        .ok_or_else(|| anyhow::anyhow!("HTTP readiness start recipe is missing"))?;
    if uses_go_readiness_probe(start)
        && matches!(
            probe,
            crate::project_runtime::ReadinessProbeV1::HttpOnApprovedPort { .. }
                | crate::project_runtime::ReadinessProbeV1::LocalServiceHealth { .. }
        )
    {
        go_runner::build_command(start, probe)
    } else {
        Ok(String::new())
    }
}

fn shell_argv(executable_id: &str, argv: &[String]) -> String {
    std::iter::once(executable_id)
        .chain(argv.iter().map(String::as_str))
        .map(shell_quote)
        .collect::<Vec<_>>()
        .join(" ")
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}
