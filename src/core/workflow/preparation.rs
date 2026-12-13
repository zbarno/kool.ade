use super::*;

/// A missing or stale link is treated as global. Only a durable link to a
/// different active feature is enough evidence to exclude a blocker.
pub(super) fn blocker_in_scope(
    state: &PlannerState,
    feature_id: Option<&str>,
    item: &crate::domain::OpenItem,
) -> bool {
    let Some(feature_id) = feature_id else {
        return true;
    };
    let mut targets = state
        .active_features
        .iter()
        .filter(|(id, _)| id == feature_id);
    let Some((_, body)) = targets.next() else {
        return true;
    };
    if targets.next().is_some() {
        return true;
    }
    let Ok(Some(target)) = crate::domain::ArtifactIdentity::from_markdown(body) else {
        return true;
    };
    if state
        .active_features
        .iter()
        .filter(|(_, body)| {
            crate::domain::ArtifactIdentity::from_markdown(body)
                .is_ok_and(|identity| identity.is_some_and(|identity| identity.uid == target.uid))
        })
        .count()
        != 1
    {
        return true;
    }
    if let Some(uid) = item.feature_uid.as_deref() {
        if uid == target.uid {
            return true;
        }
        let mut siblings = state.active_features.iter().filter(|(_, body)| {
            crate::domain::ArtifactIdentity::from_markdown(body)
                .is_ok_and(|identity| identity.is_some_and(|identity| identity.uid == uid))
        });
        let Some((sibling_id, _)) = siblings.next() else {
            return true;
        };
        if siblings.next().is_some() || item.feature_id.as_deref() != Some(sibling_id.as_str()) {
            return true;
        }
        return state
            .active_features
            .iter()
            .filter(|(id, _)| id == sibling_id)
            .count()
            != 1;
    }
    // Slug-only links predate immutable feature identities and cannot safely
    // prove that a blocker belongs to a different feature.
    true
}

fn blockers_remain(state: &PlannerState, nt: &NormalizedTurn) -> bool {
    let feature_id = state.active_feature.as_ref().map(|(id, _)| id.as_str());
    state.items.iter().any(|item| {
        item.priority == crate::domain::Priority::Blocking
            && !nt.resolved.contains(&item.id)
            && !nt.updates.iter().any(|(id, patch)| {
                id == &item.id
                    && patch
                        .priority
                        .is_some_and(|p| p != crate::domain::Priority::Blocking)
            })
            && blocker_in_scope(state, feature_id, item)
    }) || nt.added.iter().any(|item| {
        item.priority == crate::domain::Priority::Blocking
            && blocker_in_scope(state, feature_id, item)
    }) || nt.updates.iter().any(|(id, patch)| {
        patch.priority == Some(crate::domain::Priority::Blocking)
            && state
                .items
                .iter()
                .find(|item| item.id == *id)
                .is_none_or(|item| blocker_in_scope(state, feature_id, item))
    })
}

impl TaskRoutingSnapshot {
    pub(crate) fn for_active_feature(state: &PlannerState) -> anyhow::Result<Self> {
        let Some((id, body)) = &state.active_feature else {
            return Ok(Self::default());
        };
        let identity = crate::domain::ArtifactIdentity::from_markdown(body)?;
        crate::core::planning_work::routing_for_feature(
            &state.planning_store,
            id,
            identity.as_ref().map(|i| i.uid.as_str()),
        )
    }
}

/// Called after ordinary envelope validation but before any writes.
pub fn prepare(
    state: &PlannerState,
    env: &TurnEnvelope,
    nt: &mut NormalizedTurn,
    purpose: TurnPurpose,
) -> Result<(), Vec<String>> {
    let mut workflow = state.workflow.clone();
    if purpose == TurnPurpose::GenerateTasks {
        if !workflow.ready(state.planning_contract()) {
            return Err(vec!["Task generation requires approval of a ready, current specification. Continue the interview first.".into()]);
        }
        if !nt.document_updates.is_empty()
            || !nt.added.is_empty()
            || !nt.updates.is_empty()
            || !nt.resolved.is_empty()
            || env.interview.is_some()
        {
            return Err(vec!["Task generation must use the approved specification without changing the interview or open items.".into()]);
        }
        let brief = workflow.brief.as_ref().unwrap().clone();
        validate_brief(&brief)?;
        if blockers_remain(state, nt) {
            return Err(vec![
                "Resolve blocking questions before task generation.".into(),
            ]);
        }
        let stories = env.task_stories.clone().unwrap_or_default();
        validate_stories(&brief, &stories)?;
        let manifest = crate::core::project_repos::ProjectManifest::load(&state.planning_store)
            .map_err(|error| vec![error.to_string()])?;
        for story in &stories {
            if story.target_repository.is_empty() {
                return Err(vec![
                    "Every generated task needs an explicit target_repository".into(),
                ]);
            }
            let id = story.target_repository.as_str();
            if !manifest.repositories.iter().any(|repo| repo.id == id) {
                return Err(vec![format!("Unknown target repository {id}")]);
            }
        }
        let feature_id = state.active_feature.as_ref().map(|(id, _)| id.clone());
        // Identity guard: a batch may only be generated for the feature the
        // interview is actually about. Drift between the brief's subject and
        // the active feature once slipped a batch stamped with one identity
        // while narrating another, deadlocking the implementation queue with
        // no visible reason.
        let declared = feature_ids_in(&brief.feature_name);
        if let Some(problem) = brief_target_problem_with_store(
            &declared,
            feature_id.as_deref(),
            &|id| {
                crate::artifacts::product_docs::current_document(
                    &state.planning_store,
                    &format!("feature:{id}"),
                )
                .is_ok_and(|document| document.is_some())
            },
            &state.planning_store,
        ) {
            return Err(vec![problem]);
        }
        if let Some(id) = &feature_id
            && !feature_approved(&state.planning_store, &workflow, id)
        {
            return Err(vec![format!("{id} needs explicit implementation approval")]);
        }
        nt.task_batch = Some(TaskBatch {
            brief,
            specification: state.planning_contract().unwrap().to_string(),
            feature_id: feature_id.clone(),
            contract: crate::core::contract_snapshot::freeze(state)
                .map_err(|error| vec![error.to_string()])?,
            repository_git_intents: feature_id
                .as_deref()
                .and_then(|id| workflow.feature_git_intents.get(id).cloned())
                .or_else(|| {
                    feature_id
                        .is_none()
                        .then(|| workflow.standalone_task_git_intents.clone())
                })
                .unwrap_or_default(),
            task_routing: TaskRoutingSnapshot::for_active_feature(state)
                .map_err(|err| vec![err.to_string()])?,
            stories,
        });
        workflow.brief.as_mut().unwrap().ready_for_tasks = false;
        nt.next_question_id = None;
    } else if nt.requested_action.is_none() {
        if env
            .task_stories
            .as_ref()
            .is_some_and(|tasks| !tasks.is_empty())
            || env
                .task_outline
                .as_ref()
                .is_some_and(|tasks| !tasks.is_empty())
        {
            return Err(vec!["Task stories were returned before the user approved task generation; no changes were saved.".into()]);
        }
        // Any further interview invalidates the previous readiness decision.
        if let Some(brief) = &mut workflow.brief {
            brief.ready_for_tasks = false;
        }
        if let Some(brief) = &env.interview {
            if brief.ready_for_tasks {
                validate_brief(brief)?;
                if blockers_remain(state, nt) {
                    return Err(vec![
                        "Resolve blocking questions before offering task generation.".into(),
                    ]);
                }
                let updated_feature = state.active_feature.as_ref().and_then(|(id, _)| {
                    nt.document_updates
                        .iter()
                        .find(|(document, _)| document == &format!("feature:{id}"))
                        .map(|(_, body)| body.as_str())
                });
                let updated_product = if nt
                    .document_updates
                    .iter()
                    .any(|(document, _)| document.starts_with("product:"))
                {
                    crate::artifacts::product_docs::render_product_with_updates(
                        &state.planning_store,
                        &nt.document_updates,
                    )
                    .map_err(|error| vec![error.to_string()])?
                } else {
                    None
                };
                let spec = updated_feature
                    .or(updated_product.as_deref())
                    .or(state.planning_contract())
                    .unwrap_or_default();
                if spec.trim().is_empty() {
                    return Err(vec![
                        "A specification is required before offering task generation.".into(),
                    ]);
                }
                workflow.reviewed_specification = Some(spec.to_owned());
                nt.next_question_id = None;
                if purpose == TurnPurpose::ReviewForGeneration {
                    nt.assistant_message.push_str("\n\nThe task plan is ready. The application will now check the approved contract and continue task generation.");
                } else {
                    nt.assistant_message.push_str(&format!("\n\nThe goal and scope for {} are ready to break down. Use the Generate task stories action when you want Kool.ad/e to prepare the work, or keep refining the plan.", brief.feature_name));
                }
            }
            workflow.brief = Some(brief.clone());
        }
    }
    if workflow != state.workflow {
        nt.workflow = Some(workflow);
    }
    Ok(())
}

pub(super) fn substantive(text: &str) -> bool {
    let s = text.trim();
    !s.is_empty()
        && !matches!(
            s.to_ascii_lowercase().as_str(),
            "tbd" | "todo" | "..." | "n/a"
        )
}

fn validate_brief(b: &InterviewBrief) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    for (name, value) in [
        ("feature name", &b.feature_name),
        ("problem", &b.problem),
        ("goal", &b.goal),
        ("target users", &b.target_users),
        ("intended outcome", &b.intended_outcome),
    ] {
        if !substantive(value) {
            errors.push(format!("Interview is missing {name}."));
        }
    }
    for (name, values) in [
        ("success criteria", &b.success_criteria),
        ("scope", &b.in_scope),
        ("exclusions", &b.out_of_scope),
        ("constraints", &b.constraints),
    ] {
        if values.is_empty() || values.iter().any(|v| !substantive(v)) {
            errors.push(format!(
                "Interview must establish {name} (explicitly state when none apply)."
            ));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}
