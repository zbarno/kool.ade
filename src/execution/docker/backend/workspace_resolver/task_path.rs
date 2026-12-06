use super::OwnedTaskWorkspaceResolver;
use std::path::Path;

impl OwnedTaskWorkspaceResolver {
    /// Reports whether a path is inside the application-managed task-clone
    /// tree. Callers still construct this resolver before mounting the path;
    /// this check only selects the appropriate execution policy.
    pub fn is_task_clone_path(projects_root: &Path, task_clone: &Path) -> bool {
        let Ok(projects) = projects_root.canonicalize() else {
            return false;
        };
        if std::fs::symlink_metadata(task_clone)
            .is_ok_and(|metadata| metadata.file_type().is_symlink())
        {
            return false;
        }
        let Ok(root) = task_clone.canonicalize() else {
            return false;
        };
        let Ok(relative) = root.strip_prefix(projects) else {
            return false;
        };
        let components = relative
            .components()
            .map(|part| part.as_os_str().to_str())
            .collect::<Option<Vec<_>>>();
        let Some(components) = components else {
            return false;
        };
        components.len() == 4
            && components[1] == "task-repositories"
            && components
                .iter()
                .all(|component| super::safe_component(component))
            && std::fs::symlink_metadata(root.join(".git"))
                .is_ok_and(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_only_task_clone_paths() {
        let root = std::env::temp_dir().join(format!("koolade-task-path-{}", uuid::Uuid::new_v4()));
        let projects = root.join("projects");
        let task = projects
            .join("sample-project-1234567890abcdef")
            .join("task-repositories")
            .join("root")
            .join("ticket-1234567890abcdef");
        std::fs::create_dir_all(task.join(".git")).unwrap();
        let checkout = projects.join("ordinary-checkout");
        std::fs::create_dir_all(checkout.join(".git")).unwrap();

        assert!(OwnedTaskWorkspaceResolver::is_task_clone_path(
            &projects, &task
        ));
        assert!(!OwnedTaskWorkspaceResolver::is_task_clone_path(
            &projects, &checkout
        ));
        assert!(!OwnedTaskWorkspaceResolver::is_task_clone_path(
            &projects, &root
        ));

        std::fs::remove_dir_all(root).unwrap();
    }
}
