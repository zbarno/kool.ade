use crate::{
    project_runtime::AppSurface,
    ui::{Surface, task_detail},
};

mod cargo_template;
mod recipe_fields;

#[derive(Clone)]
struct Draft {
    surface: AppSurface,
    root: String,
    fixture_ref: String,
    artifact_paths: String,
    cargo_binary_name: String,
    cargo_test_filter: String,
    build: task_detail::RuntimeRecipeInput,
    test: task_detail::RuntimeRecipeInput,
    start: task_detail::RuntimeRecipeInput,
    required_dependencies: Vec<String>,
    readiness_port: String,
    readiness_path: String,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            surface: AppSurface::Web,
            root: ".".into(),
            fixture_ref: String::new(),
            artifact_paths: String::new(),
            cargo_binary_name: String::new(),
            cargo_test_filter: String::new(),
            build: Default::default(),
            test: Default::default(),
            start: Default::default(),
            required_dependencies: Vec::new(),
            readiness_port: String::new(),
            readiness_path: "/".into(),
        }
    }
}

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &mut dyn Surface,
    ticket: &str,
    revision: u64,
    prepared_dependencies: &[task_detail::PreparedDependencyChoice],
) {
    paint_with_dispatch(ui, ticket, revision, prepared_dependencies, |command| {
        surface.dispatch(command);
    });
}

fn paint_with_dispatch(
    ui: &mut egui::Ui,
    ticket: &str,
    revision: u64,
    prepared_dependencies: &[task_detail::PreparedDependencyChoice],
    mut dispatch: impl FnMut(crate::ui::ApplicationCommand),
) {
    egui::CollapsingHeader::new("Add a custom application target")
        .id_salt(("runtime_target_override", ticket))
        .show(ui, |ui| {
            ui.label("Use this for an unrecognized app root or an ambiguous monorepo target.");
            let id = egui::Id::new(("runtime_target_draft", ticket));
            let mut draft = ui
                .ctx()
                .data_mut(|data| data.get_temp::<Draft>(id))
                .unwrap_or_default();
            ui.horizontal_wrapped(|ui| {
                ui.push_id(("runtime_target_surface", ticket), |ui| {
                    for choice in [
                        AppSurface::Web,
                        AppSurface::LinuxDesktop,
                        AppSurface::HeadlessService,
                    ] {
                        ui.selectable_value(&mut draft.surface, choice, surface_label(choice));
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label("App root relative to repository");
                ui.text_edit_singleline(&mut draft.root);
            });
            ui.horizontal(|ui| {
                ui.label("Runtime QA fixture reference (optional)");
                ui.text_edit_singleline(&mut draft.fixture_ref);
            });
            if draft.surface == AppSurface::LinuxDesktop {
                ui.label("For an offline Git fixture, enter git-bundle-v1: followed by the bundle's repository-relative build artifact path.");
                let has_recipe_draft = [&draft.build, &draft.test, &draft.start]
                    .iter()
                    .any(|recipe| {
                        !recipe.executable_id.is_empty()
                            || !recipe.argv_lines.is_empty()
                            || !recipe.allowed_env_keys_lines.is_empty()
                            || !recipe.additional_build_output_paths_lines.is_empty()
                    });
                ui.add_enabled_ui(!has_recipe_draft, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Cargo binary name");
                        ui.text_edit_singleline(&mut draft.cargo_binary_name);
                    });
                    ui.horizontal(|ui| {
                        ui.label("Cargo test name filter (optional)");
                        ui.text_edit_singleline(&mut draft.cargo_test_filter);
                    });
                });
                if has_recipe_draft {
                    ui.label("Cargo template inputs are locked after filling.");
                }
                let binary_name = draft.cargo_binary_name.trim().to_owned();
                let test_filter = draft.cargo_test_filter.trim().to_owned();
                let cargo_name_valid = !binary_name.is_empty()
                    && !binary_name.starts_with('-')
                    && binary_name != "examples"
                    && binary_name.len() <= 128
                    && binary_name.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
                    })
                    && (test_filter.is_empty()
                        || cargo_template::valid_test_filter(&test_filter));
                if ui
                    .add_enabled(
                        cargo_name_valid
                            && !has_recipe_draft
                            && draft.artifact_paths.is_empty()
                            && draft.root.trim() == ".",
                        egui::Button::new("Fill offline Cargo desktop recipes"),
                    )
                    .clicked()
                {
                    cargo_template::fill(
                        &mut draft,
                        &binary_name,
                        (!test_filter.is_empty()).then_some(test_filter.as_str()),
                    );
                }
            }
            ui.label("Choose which environment variable names each recipe may read.");
            let repository_root_error =
                crate::project_runtime::validate_custom_target_root(draft.root.trim()).err();
            if let Some(message) = repository_root_error {
                ui.colored_label(egui::Color32::LIGHT_RED, message);
            }
            recipe_fields::paint(ui, "Build recipe", &mut draft.build, true);
            ui.label("Build artifact paths relative to the app root, one per line (leave empty for Test-only targets)");
            ui.text_edit_multiline(&mut draft.artifact_paths);
            recipe_fields::paint(ui, "Test recipe", &mut draft.test, false);
            recipe_fields::paint(ui, "Start recipe", &mut draft.start, false);
            if draft.surface == AppSurface::LinuxDesktop {
                ui.label("Start checks the app process on a private display. Kool.ad/e may request to prepare Xvfb.");
            }
            if prepared_dependencies.is_empty() {
                ui.label("No retained package cache preparations are available for this task.");
            } else {
                ui.collapsing("Prepared dependencies for this target", |ui| {
                    let labels = super::target_picker::disambiguated_dependency_labels(
                        prepared_dependencies,
                    );
                    for (dependency, label) in prepared_dependencies.iter().zip(labels) {
                        let mut selected = draft
                            .required_dependencies
                            .contains(&dependency.request_id);
                        if ui.checkbox(&mut selected, label).changed() {
                            if selected {
                                draft.required_dependencies
                                    .push(dependency.request_id.clone());
                            } else {
                                draft.required_dependencies
                                    .retain(|id| id != &dependency.request_id);
                            }
                        }
                    }
                    ui.label("Kool.ad/e verifies selected same-task cache snapshots before saving the target.");
                });
            }
            if draft.surface == AppSurface::Web || draft.surface == AppSurface::HeadlessService {
                ui.horizontal(|ui| {
                    ui.label("Approved readiness port");
                    ui.text_edit_singleline(&mut draft.readiness_port);
                });
                ui.horizontal(|ui| {
                    ui.label("Readiness path");
                    ui.text_edit_singleline(&mut draft.readiness_path);
                });
            }
            ui.label("Arguments are optional separate argv items, one per line. Shell evaluation is not supported.");
            ui.label("Start can use an executable path relative to the app root, such as dist/my-app.");
            let has_recipe = [&draft.build, &draft.test, &draft.start]
                .iter()
                .any(|recipe| !recipe.executable_id.trim().is_empty());
            let has_build = !draft.build.executable_id.trim().is_empty();
            let has_start = !draft.start.executable_id.trim().is_empty();
            if has_start && !has_build {
                ui.label("Start requires a Build recipe so its outputs can be verified.");
            }
            let has_artifacts = !draft
                .artifact_paths
                .lines()
                .all(|line| line.trim().is_empty());
            let artifact_configuration_valid = if has_build {
                has_artifacts
            } else {
                !has_artifacts
            };
            if ui
                .add_enabled(
                    !draft.root.trim().is_empty()
                        && repository_root_error.is_none()
                        && has_recipe
                        && (!has_start || has_build)
                        && artifact_configuration_valid,
                    egui::Button::new("Approve and save custom target"),
                )
                .clicked()
            {
                dispatch(crate::ui::ApplicationCommand::TaskDetail(
                    task_detail::Command::AddRuntimeTarget {
                        ticket: ticket.to_owned(),
                        app_surface: draft.surface,
                        project_relative_root: draft.root.trim().to_owned(),
                        fixture_ref: draft.fixture_ref.trim().to_owned(),
                        artifact_paths: draft.artifact_paths.clone(),
                        build: draft.build.clone(),
                        test: draft.test.clone(),
                        start: Box::new(draft.start.clone()),
                        required_dependencies: draft.required_dependencies.clone(),
                        approval_proof:
                            crate::ui::layout::RuntimeTargetApprovalProof::from_user_approval_click(
                            ),
                        readiness_port: draft.readiness_port.clone(),
                        readiness_path: draft.readiness_path.clone(),
                        expected_manifest_revision: revision,
                    },
                ));
            }
            ui.ctx().data_mut(|data| data.insert_temp(id, draft));
        });
}

#[cfg(test)]
pub(super) fn seed_test_repository_root_draft(
    context: &egui::Context,
    ticket: &str,
    surface: AppSurface,
) {
    let draft = Draft {
        surface,
        root: "./".into(),
        artifact_paths: "dist/index.html".into(),
        build: task_detail::RuntimeRecipeInput {
            executable_id: "node".into(),
            argv_lines: "build.js\n--release".into(),
            allowed_env_keys_lines: "APP_BUILD_MODE".into(),
            ..Default::default()
        },
        start: task_detail::RuntimeRecipeInput {
            executable_id: "node".into(),
            argv_lines: "server.js".into(),
            allowed_env_keys_lines: "APP_RUNTIME_MODE".into(),
            ..Default::default()
        },
        fixture_ref: "fixture-web-smoke".into(),
        readiness_port: "8080".into(),
        readiness_path: "/health".into(),
        ..Draft::default()
    };
    context.data_mut(|data| {
        data.insert_temp(egui::Id::new(("runtime_target_draft", ticket)), draft);
    });
}

#[cfg(test)]
pub(super) fn seed_test_only_target_draft(context: &egui::Context, ticket: &str) {
    let draft = Draft {
        surface: AppSurface::HeadlessService,
        root: "./".into(),
        test: task_detail::RuntimeRecipeInput {
            executable_id: "python".into(),
            argv_lines: "-m\nunittest".into(),
            ..Default::default()
        },
        ..Draft::default()
    };
    context.data_mut(|data| {
        data.insert_temp(egui::Id::new(("runtime_target_draft", ticket)), draft);
    });
}

fn surface_label(surface: AppSurface) -> &'static str {
    match surface {
        AppSurface::Web => "Web",
        AppSurface::LinuxDesktop => "Linux desktop",
        AppSurface::HeadlessService => "Headless service",
        AppSurface::UnsupportedTarget => "Unsupported",
    }
}

#[cfg(test)]
#[path = "target_override_tests.rs"]
mod tests;
