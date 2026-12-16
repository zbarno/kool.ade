use super::super::*;
use super::source;
use crate::artifacts::planning_store::PlanningStore;
use std::path::Path;

pub(super) struct Request<'a> {
    pub(super) planning_store: &'a PlanningStore,
    pub(super) state_root: &'a Path,
    pub(super) code_root: &'a Path,
    pub(super) repo: &'a Path,
    pub(super) ticket: &'a str,
    pub(super) text: &'a str,
    pub(super) task_uid: Option<&'a str>,
    pub(super) metadata: &'a Option<crate::artifacts::task_docs::TaskMetadata>,
    pub(super) publication_mode: PublicationMode,
    pub(super) prerequisite:
        Option<&'a crate::core::executable_workflow::feature::group::PrerequisiteBase>,
    pub(super) dir: &'a Path,
    pub(super) runner: &'a Runner,
}

pub(super) fn load_or_create(request: Request<'_>) -> anyhow::Result<Implementation> {
    let Request {
        planning_store,
        state_root,
        code_root,
        repo,
        ticket,
        text,
        task_uid,
        metadata,
        publication_mode,
        prerequisite,
        dir,
        runner,
    } = request;
    let metadata = metadata
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Executable task is missing its approved Git intent"))?;
    metadata.validate_for_execution()?;
    let state = if dir.join("state.json").exists() {
        let mut state = read_state_file(&dir.join("state.json"))?;
        let ticket_path_matches = state.ticket == ticket
            || task_uid.is_some_and(|uid| state.task_uid.as_deref() == Some(uid));
        let ticket_identity_matches =
            task_uid.is_none_or(|uid| state.task_uid.as_deref() == Some(uid));
        anyhow::ensure!(
            ticket_path_matches && state.ticket_text == text && ticket_identity_matches,
            "Ticket changed since implementation started (path match: {ticket_path_matches}, text match: {}, identity match: {ticket_identity_matches}). Review the existing task repository before starting a revised ticket.",
            state.ticket_text == text
        );
        task_repository::validate_task_path(state_root, &state)?;
        anyhow::ensure!(
            state.task_repository_allocation_key.is_some(),
            "Saved task repository allocation identity is missing"
        );
        if state.destination_branch.is_none() {
            state.destination_branch = metadata.destination_branch.clone();
        }
        state.ticket = ticket.to_owned();
        let cache = task_repository::cache_for_state(code_root, planning_store, &state, runner)?;
        anyhow::ensure!(
            state.source_ref.is_some() && state.source_commit.is_some(),
            "Saved task source commit is missing; the task repository is preserved"
        );
        let manifest = crate::core::project_repos::ProjectManifest::load(planning_store)?;
        let mapped_checkout =
            manifest.target(planning_store, code_root, &metadata.repository_id)?;
        if state.status != ImplementationStatus::Completed
            && let Some(detail) =
                source::missing_saved_ref(&mapped_checkout, &state, &cache, runner)?
        {
            state.status = ImplementationStatus::Blocked;
            state.detail = detail.clone();
            save(dir, &state)?;
            return Err(
                crate::core::implementation::initial_reconciliation::support::user_action(detail),
            );
        }
        anyhow::ensure!(
            state.source_branch.as_deref() == metadata.source_branch.as_deref()
                && state.source_ref.as_deref() == metadata.source_branch.as_deref()
                && state.source_commit.as_deref() == metadata.source_sha.as_deref()
                && state.destination_branch.as_deref() == metadata.destination_branch.as_deref()
                && state.repository_id.as_deref() == Some(metadata.repository_id.as_str()),
            "Task Git intent changed after implementation started. Review the existing task repository before resuming."
        );
        save(dir, &state)?;
        state
    } else {
        let saved_plan = initial_reconciliation::load_plan(dir)?;
        let source = match saved_plan.as_ref() {
            Some(plan) => source::resume_from_plan(
                planning_store,
                code_root,
                ticket,
                Some(metadata),
                plan,
                runner,
            )?,
            None => source::resolve(source::Request {
                planning_store,
                code_root,
                dir,
                ticket,
                metadata: Some(metadata),
                runner,
            })?,
        };
        let task_repository_path =
            task_repository::task_path(state_root, &source.repository_id, ticket)?;
        let destination = source.destination_branch;
        let head = if let Some(start) = prerequisite {
            anyhow::ensure!(
                source.source_commit == source.base_commit && saved_plan.is_none(),
                "group prerequisites require a resolved assigned source"
            );
            source.cache.import_local_branch(
                &start.workspace,
                &format!("koolade-cache/{}", start.commit),
                &start.commit,
                runner,
            )?
        } else {
            source.base_commit
        };
        let explicit_source = metadata.source_branch.clone();
        let source_ref = Some(source.source_ref);
        let source_commit = Some(source.source_commit);
        let repository_id = Some(source.repository_id);
        let project_id = Some(task_repository::project_id(state_root)?);
        let repository_identity = Some(source.cache.identity);
        let push_repository = source.cache.push_identity_url.clone();
        let repository_cache = Some(source.cache.path);
        let repository_kind = TaskRepositoryKind::Clone;
        let dependency_context = match prerequisite {
            Some(start) => Some(start.context.clone()),
            None => {
                completed_dependency_context_with_store(planning_store, state_root, ticket, text)?
            }
        };
        Implementation {
            ticket: ticket.into(),
            task_uid: task_uid.map(str::to_owned),
            ticket_text: text.to_owned(),
            // The task's reviewed TaskIntent is private local state and is the
            // operative scope snapshot for implementation. Published feature
            // documents are context, never a mutable sibling file in storage.
            approved_specification: Some(text.to_owned()),
            approved_product_context: scoped_product_context_with_store(planning_store, ticket)?,
            completed_dependency_context: dependency_context,
            manager_repair_context: None,
            interrupted_correction_context: None,
            branch: format!("koolade/{}", key(ticket)),
            source_branch: explicit_source,
            source_ref,
            source_commit,
            repository_id,
            project_id,
            workspace_uid: Some(planning_store.project_id.hyphenated().to_string()),
            repository_identity,
            push_repository,
            repository_cache,
            task_repository_allocation_key: Some(key(ticket)),
            destination_branch: metadata.destination_branch.clone(),
            base: destination,
            base_commit: head,
            task_repository_ready: false,
            task_repositories: vec![task_repository_path.clone()],
            task_repository_commits: std::collections::BTreeMap::new(),
            task_repository: task_repository_path,
            task_repository_kind: repository_kind,
            status: ImplementationStatus::Preparing,
            detail: String::new(),
            pr_url: None,
            verified_head: None,
            auto_merge: publication_mode == PublicationMode::AutoPublish,
            merged_commit: None,
            pr_state: None,
            pr_details: None,
            pr_checked_at: None,
            pr_check_attempted_at: None,
            pr_check_error: None,
            independent_check: None,
            cleanup: Default::default(),
        }
    };

    if let Some(start) = prerequisite {
        anyhow::ensure!(
            state.base_commit == start.commit
                && state.completed_dependency_context.as_ref() == Some(&start.context),
            "saved child workspace does not match its reviewed prerequisites"
        );
    }
    if let Some(task) = crate::core::lifecycle::LifecycleStore::new(planning_store)
        .task_for_planning_item(ticket)?
    {
        let repository_uid = state
            .repository_id
            .as_deref()
            .map(|repository_id| {
                crate::core::project_repos::stable_uid(
                    &planning_store.project_id.hyphenated().to_string(),
                    "repository",
                    repository_id,
                )
            })
            .unwrap_or_default();
        let repository_remote = crate::core::project_repos::ProjectManifest::load(planning_store)?
            .repositories
            .into_iter()
            .find(|repository| Some(repository.id.as_str()) == state.repository_id.as_deref())
            .map(|repository| repository.remote)
            .unwrap_or_default();
        crate::core::self_improvement::SelfImprovementStore::new(planning_store)
            .authorize_task_source(crate::core::self_improvement::TaskSourceAuthorization {
                feature_uid: &task.feature_uid,
                task_uid: &task.task_uid,
                repository_uid: &repository_uid,
                repository_remote: &repository_remote,
                source_ref: state.source_ref.as_deref(),
                source_sha: state.source_commit.as_deref(),
                destination_ref: state.destination_branch.as_deref(),
                isolated_clone: state.task_repository_kind == TaskRepositoryKind::Clone,
            })?;
    }

    if state.task_repository_kind == TaskRepositoryKind::Clone {
        crate::core::implementation::repository_cache::load_task_git_identity(dir, repo, runner)?;
    }
    let workspace_uid = planning_store.project_id.hyphenated().to_string();
    anyhow::ensure!(
        state.task_repository_allocation_key.is_some(),
        "Saved task repository allocation identity is missing"
    );
    anyhow::ensure!(
        state
            .task_uid
            .as_deref()
            .is_some_and(|value| crate::execution::contract::validate_identifier(value).is_ok()),
        "Saved TaskIntent task identity is missing or invalid"
    );
    if let Some(expected_uid) = task_uid {
        anyhow::ensure!(
            state.task_uid.as_deref() == Some(expected_uid),
            "Saved task state belongs to a different task identity"
        );
    }
    anyhow::ensure!(
        state.workspace_uid.as_deref() == Some(workspace_uid.as_str()),
        "Saved task state belongs to a different local project store"
    );

    Ok(state)
}
