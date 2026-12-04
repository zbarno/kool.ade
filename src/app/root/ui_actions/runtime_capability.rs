use super::{KooladeApp, Screen};
use crate::app::root::runtime_binding::Binding;
use crate::{
    project_runtime::{
        AppSurface, DiscoveryContext, ExecutionRecipeV1, NetworkRequirement, ProjectRuntimeStore,
        ReadinessProbeV1, RecipeSource, RuntimeOperation,
    },
    ui::task_detail::RuntimeRecipeOperation,
};

mod recipe_artifacts;
mod target_override;
mod trusted_adapter;

impl KooladeApp {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn add_runtime_target(
        &mut self,
        ticket: &str,
        app_surface: AppSurface,
        project_relative_root: &str,
        fixture_ref: &str,
        artifact_paths: &str,
        build: &crate::ui::task_detail::RuntimeRecipeInput,
        test: &crate::ui::task_detail::RuntimeRecipeInput,
        start: &crate::ui::task_detail::RuntimeRecipeInput,
        required_dependencies: &[String],
        approval_proof: crate::ui::layout::RuntimeTargetApprovalProof,
        readiness_port: &str,
        readiness_path: &str,
        expected_revision: u64,
    ) {
        let result = match &self.screen {
            Screen::Connected(project) => target_override::add(
                project,
                ticket,
                app_surface,
                project_relative_root,
                fixture_ref,
                artifact_paths,
                build,
                test,
                start,
                required_dependencies,
                approval_proof,
                readiness_port,
                readiness_path,
                expected_revision,
            ),
            Screen::Welcome => Err("Connect a project before adding a runtime target.".into()),
        };
        self.runtime_capability_result(result);
    }

    pub(super) fn discover_runtime_targets(&mut self, ticket: &str) {
        let result = match &self.screen {
            Screen::Connected(project) => (|| {
                let binding = Binding::resolve(project, ticket)?;
                let context = DiscoveryContext {
                    workspace_id: binding
                        .workspace
                        .clone()
                        .ok_or("Task workspace identity is unavailable.")?,
                    repository_id: binding.repository.clone(),
                    owning_task_id: binding.task.clone(),
                    source_sha: binding
                        .head
                        .clone()
                        .ok_or("Task source has no verified commit yet.")?,
                };
                let checkout = binding.checkout(project)?;
                let store = ProjectRuntimeStore::new(&binding.store);
                let revision = store
                    .load_manifest()
                    .map_err(|error| error.to_string())?
                    .map_or(0, |manifest| manifest.revision);
                store
                    .discover_and_save(checkout.as_ref(), &context, revision)
                    .map(|_| {
                        "Project target discovery completed. No project commands were run."
                            .to_owned()
                    })
                    .map_err(|error| error.to_string())
            })(),
            Screen::Welcome => Err("Connect a project before discovering runtime targets.".into()),
        };
        self.runtime_capability_result(result);
    }

    pub(super) fn select_runtime_target(
        &mut self,
        ticket: &str,
        target_id: &str,
        expected_revision: u64,
    ) {
        let result = match &self.screen {
            Screen::Connected(project) => (|| {
                let binding = Binding::resolve(project, ticket)?;
                let manifest = ProjectRuntimeStore::new(&binding.store)
                    .load_manifest()
                    .map_err(|error| error.to_string())?
                    .ok_or_else(|| "Discover project targets before selecting one.".to_owned())?;
                binding.validate(&manifest)?;
                ProjectRuntimeStore::new(&binding.store)
                    .select_target_and_save(&binding.task, target_id, expected_revision)
                    .map(|_| "Project target selected.".to_owned())
                    .map_err(|error| error.to_string())
            })(),
            Screen::Welcome => Err("Connect a project before selecting a runtime target.".into()),
        };
        self.runtime_capability_result(result);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn approve_runtime_recipe(
        &mut self,
        ticket: &str,
        target_id: &str,
        ui_operation: RuntimeRecipeOperation,
        approval_proof: crate::ui::layout::RuntimeTargetApprovalProof,
        executable_id: &str,
        argv_lines: &str,
        artifact_paths: &str,
        readiness_port: &str,
        readiness_path: &str,
        expected_revision: u64,
    ) {
        let result = match &self.screen {
            Screen::Connected(project) => {
                (|| {
                    let binding = Binding::resolve(project, ticket)?;
                    let store = ProjectRuntimeStore::new(&binding.store);
                    let manifest = store
                        .load_manifest()
                        .map_err(|error| error.to_string())?
                        .ok_or_else(|| {
                            "Discover project targets before approving a recipe.".to_owned()
                        })?;
                    binding.validate(&manifest)?;
                    if !manifest.is_active_target(&binding.task, target_id) {
                        return Err(
                            "Select this task target explicitly before approving a recipe.".into(),
                        );
                    }
                    let target = manifest
                        .candidate_targets
                        .iter()
                        .find(|target| target.target_id == target_id)
                        .ok_or_else(|| "Selected target no longer exists.".to_owned())?;
                    let operation = match ui_operation {
                        RuntimeRecipeOperation::Build => RuntimeOperation::Build,
                        RuntimeRecipeOperation::Test => RuntimeOperation::Test,
                        RuntimeRecipeOperation::Start => RuntimeOperation::Start,
                    };
                    let argv: Vec<String> = argv_lines
                        .lines()
                        .map(str::trim)
                        .filter(|line| !line.is_empty())
                        .map(str::to_owned)
                        .collect();
                    if argv.len() > 128 || argv.iter().any(|arg| arg.chars().any(char::is_control))
                    {
                        return Err("Recipe arguments contain control characters or exceed the argument limit.".into());
                    }
                    let artifact_paths = recipe_artifacts::parse(artifact_paths)?;
                    let approval_id = approval_proof.receipt_uid();
                    let recipe_id = format!("user-{}", approval_id.replace('-', ""));
                    let recipe = ExecutionRecipeV1 {
                        schema_version: 1,
                        recipe_id: recipe_id.clone(),
                        source: RecipeSource::UserApproved,
                        working_directory_relative: target.project_relative_root.clone(),
                        executable_id: executable_id.trim().to_owned(),
                        argv,
                        allowed_env_keys: Vec::new(),
                        allowed_output_paths: artifact_paths.clone(),
                        timeout_seconds: 1200,
                        expected_exit_codes: vec![0],
                        expected_artifacts: artifact_paths,
                        cache_scope: None,
                        prerequisite_tool_ids: vec![executable_id.trim().to_owned()],
                        network_requirement: NetworkRequirement::Denied,
                        evidence_refs: vec![format!("user-approval:{approval_id}")],
                    };
                    let readiness = if operation == RuntimeOperation::Start {
                        Some(match target.app_surface {
                            AppSurface::Web => ReadinessProbeV1::HttpOnApprovedPort {
                                port: readiness_port
                                    .trim()
                                    .parse()
                                    .map_err(|_| "Enter a valid approved web port.".to_owned())?,
                                path: readiness_path.trim().to_owned(),
                                expected_status: 200,
                            },
                            AppSurface::LinuxDesktop => {
                                ReadinessProbeV1::PrivateDisplayProcessAlive {
                                    executable_id: executable_id.trim().to_owned(),
                                }
                            }
                            AppSurface::HeadlessService => ReadinessProbeV1::LocalServiceHealth {
                                port: readiness_port.trim().parse().map_err(|_| {
                                    "Enter a valid approved service port.".to_owned()
                                })?,
                                path: readiness_path.trim().to_owned(),
                            },
                            AppSurface::UnsupportedTarget => {
                                return Err("Unsupported targets cannot be approved.".into());
                            }
                        })
                    } else {
                        None
                    };
                    store.approve_recipe_with_readiness_and_save(
                        target_id,
                        operation,
                        recipe,
                        readiness,
                        approval_proof,
                        expected_revision,
                    )
                    .map(|_| "Runtime recipe explicitly approved and saved. It has not been executed.".to_owned())
                    .map_err(|error| error.to_string())
                })()
            }
            Screen::Welcome => Err("Connect a project before approving runtime recipes.".into()),
        };
        self.runtime_capability_result(result);
    }

    fn runtime_capability_result(&mut self, result: Result<String, String>) {
        match result {
            Ok(message) => self.toasts.success(message),
            Err(error) => self
                .toasts
                .warning(format!("Runtime capability action failed: {error}")),
        }
    }
}
