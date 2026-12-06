use super::Project;
use crate::core::{
    implementation::issue_source::{self, GitHubIssueSource},
    project_repos::ProjectManifest,
};
use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool, mpsc},
};

fn checkout(project: &Project) -> anyhow::Result<PathBuf> {
    let store = &project.state.planning_store;
    ProjectManifest::load(store)?
        .target_if_available(store, &project.state.repo_root, "root")?
        .ok_or_else(|| anyhow::anyhow!("The primary repository is unavailable"))
}

pub(super) fn matches_checkout(project: &Project, source: &GitHubIssueSource) -> bool {
    checkout(project)
        .and_then(|path| issue_source::checkout_repository(&path))
        .is_ok_and(|repository| repository.eq_ignore_ascii_case(&source.repository))
}

pub(super) fn fetch(project: &Project, reference: String) -> Result<crate::ui::IssueFetch, String> {
    let path = checkout(project).map_err(|_| "The primary repository is unavailable".to_owned())?;
    let (send, receive) = mpsc::channel();
    std::thread::Builder::new()
        .name("github-issue-intake".into())
        .spawn(move || {
            let result = issue_source::read_github_issue(
                &path,
                &reference,
                Arc::new(AtomicBool::new(false)),
            )
            .map_err(|error| error.to_string());
            let _ = send.send(result);
        })
        .map_err(|_| "Could not start the GitHub issue lookup".to_owned())?;
    Ok(receive)
}
