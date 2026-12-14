use super::super::super::super::*;
use crate::core::lifecycle::TaskRecord;
use std::{collections::BTreeSet, path::Path};

pub(super) fn validate_prefix(
    state_root: &Path,
    end_ref: &str,
    dependencies: &[(TaskRecord, Implementation)],
    order: &[usize],
    parent: &TaskRecord,
    state: &Implementation,
    runner: &Runner,
) -> anyhow::Result<BTreeSet<String>> {
    let repo = &state.task_repository;
    let base = &state.base_commit;
    anyhow::ensure!(
        runner
            .git(repo, &["merge-base", "--is-ancestor", base, end_ref])
            .is_ok(),
        "Dependency integration is not based on its approved source commit"
    );
    let recovered = runner.git(
        repo,
        &[
            "rev-list",
            "--first-parent",
            "--reverse",
            &format!("{base}..{end_ref}"),
        ],
    )?;
    let recovered = recovered
        .lines()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    anyhow::ensure!(
        recovered.last().copied().unwrap_or(base.as_str()) == end_ref,
        "Pinned dependency clone HEAD does not match the recovered integration prefix"
    );
    anyhow::ensure!(
        recovered.len() <= order.len(),
        "Assigned clone contains commits beyond the deterministic dependency integration prefix"
    );
    let children = dependencies
        .iter()
        .map(|(task, child_state)| super::super::load::ChildState {
            task: task.clone(),
            state: child_state.clone(),
        })
        .collect::<Vec<_>>();
    let direct_uids = dependencies
        .iter()
        .map(|(task, _)| task.task_uid.clone())
        .collect::<BTreeSet<_>>();
    let mut integrated = BTreeSet::new();
    let mut recovered_parent = base.to_owned();
    for (position, index) in order.iter().copied().enumerate().take(recovered.len()) {
        let (dependency, saved) = &dependencies[index];
        let merge_base = super::super::validation::select_dependency_merge_base(
            &dependency.dependency_task_uids,
            &direct_uids,
            base,
            || {
                super::super::validation::dependent_merge_base(
                    state_root,
                    &children[index],
                    &children,
                    parent,
                    state,
                    &integrated,
                    runner,
                )
            },
        )?;
        let head = saved.verified_head.as_deref().expect("validated head");
        let dependency_repo = saved
            .task_repository
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("Dependency repository path is not UTF-8"))?;
        runner.git(repo, &["fetch", "--no-tags", dependency_repo, head])?;
        anyhow::ensure!(
            runner.git(repo, &["rev-parse", "FETCH_HEAD"])? == head,
            "Fetched dependency head differs from its independently reviewed commit"
        );
        super::super::git::validate_recovered_commit(
            repo,
            recovered[position],
            &super::super::git::ReviewedMerge {
                task_uid: &dependency.task_uid,
                display_id: dependency
                    .planning_item_uid
                    .as_deref()
                    .unwrap_or(&dependency.task_uid),
                reviewed_head: head,
                dependency_head: &merge_base,
                current: &recovered_parent,
            },
            runner,
        )?;
        recovered_parent = recovered[position].to_owned();
        integrated.insert(dependency.task_uid.clone());
    }
    Ok(integrated)
}
