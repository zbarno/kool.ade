use super::*;
use crate::{
    artifacts::planning_store::{PlanningStore, StoreMode},
    core::planning_work::Work,
};
use std::process::Command;

fn git(path: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(path)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?} failed");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn selected_repository(root: &Path) -> (String, String) {
    std::fs::create_dir_all(root).unwrap();
    git(root, &["init", "--initial-branch=assessment-source"]);
    git(root, &["config", "user.name", "Synthetic Assessment"]);
    git(
        root,
        &["config", "user.email", "assessment@example.invalid"],
    );
    std::fs::write(root.join("README.md"), "synthetic source\n").unwrap();
    git(root, &["add", "README.md"]);
    git(root, &["commit", "-m", "Seed synthetic source"]);
    crate::core::gitops::current_branch_and_head(root).unwrap()
}

#[test]
fn unowned_feature_gets_a_private_primary_source_assignment() {
    let repo = tempfile::tempdir().unwrap();
    let (branch, head) = selected_repository(repo.path());
    let state = tempfile::tempdir().unwrap();
    let store = PlanningStore::new(Uuid::new_v4(), state.path(), StoreMode::ManagedLocal);
    let feature = Uuid::new_v4().to_string();

    let source = PlanningSource::for_feature(&store, &[], &feature, 7, repo.path())
        .unwrap()
        .unwrap();
    assert_eq!(source.repository_id, "root");
    assert_eq!(source.source_ref, branch);
    assert_eq!(source.source_sha, head);
    let PlanningSourceKind::FeatureAssessment {
        assessment_id,
        feature_uid,
    } = source.source
    else {
        panic!("unowned feature must receive its own assessment assignment");
    };
    assert_ne!(assessment_id.to_string(), feature);
    assert_eq!(feature_uid, feature);
}

#[test]
fn task_link_without_current_root_intent_never_falls_back_to_project_source() {
    let state = tempfile::tempdir().unwrap();
    let store = PlanningStore::new(Uuid::new_v4(), state.path(), StoreMode::ManagedLocal);
    let feature = Uuid::new_v4().to_string();
    let repo = tempfile::tempdir().unwrap();
    let mut task = Work::new(
        "task".into(),
        "Task".into(),
        "Inspect assigned source".into(),
        String::new(),
    );
    task.feature_uid = Some(feature.clone());

    let result = PlanningSource::for_feature(&store, &[task], &feature, 1, repo.path());
    assert!(result.is_err());
}
