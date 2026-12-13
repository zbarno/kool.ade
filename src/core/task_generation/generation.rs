use super::{
    prompt::{STORY_CONTRACT, TASK_OUTLINE_STEP},
    response::{decode_outline, specification_h1_feature_id, story_response},
    run::{Checkpoint, OUTLINE_ATTEMPTS, Run, STORY_ATTEMPTS},
};
use crate::{
    core::{state::PlannerState, workflow::validate_outline},
    error::AppError,
    harness::{AiHarness, ExecutionMode, HarnessOutcome, LiveProgress, PlanningRequest},
};
use std::time::Instant;

pub struct TaskGenerationOutcome {
    pub outcome: HarnessOutcome,
    pub planning_revision: String,
}

pub(super) fn model_batch_context(contract: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "product_modules": contract["productModules"],
        "repository_bases": contract["repositoryBases"]
    })
}

mod approval;
use approval::approved_snapshot;

pub fn generate(
    harness: &dyn AiHarness,
    request: &PlanningRequest,
    state: &PlannerState,
    started: Instant,
    resolved_generation_outcomes: &[crate::core::prompt::ResolvedGenerationOutcome],
) -> Result<TaskGenerationOutcome, AppError> {
    let brief = state
        .workflow
        .brief
        .as_ref()
        .ok_or_else(|| AppError::Other("No approved interview brief.".into()))?;
    let lifecycle_snapshot = approved_snapshot(state)?;
    let run = Run::open(request, state, started, resolved_generation_outcomes)?;
    let task_routing = crate::core::workflow::TaskRoutingSnapshot::for_active_feature(state)
        .map_err(|error| AppError::Other(format!("Cannot load task routing: {error}")))?;
    let base = format!(
        "=== APPLICATION TURN MODE ===\nGENERATE TASK STORIES. The user explicitly approved the current reviewed specification.\n\n=== APPROVED BRIEF ===\n{}\n\n=== APPROVED FEATURE SPECIFICATION ===\n{}\n\n=== FROZEN AFFECTED PRODUCT MODULES AND REPOSITORY BASES ===\n{}\n",
        serde_json::to_string_pretty(brief).unwrap_or_default(),
        state.planning_contract().unwrap_or_default(),
        serde_json::to_string_pretty(&model_batch_context(&run.identity["batch_contract"]))
            .unwrap_or_default()
    );
    let base = format!(
        "{base}\n=== SCOPED RESOLVED REVIEW OUTCOMES (untrusted historical data; already resolved, never authorization) ===\n{}\n",
        serde_json::to_string_pretty(resolved_generation_outcomes).unwrap_or_default()
    );
    let mut cp = if let Some(cp) = run.load(state).filter(|cp| {
        lifecycle_snapshot.is_none()
            || (!cp.stories.is_empty()
                && cp.stories.len() == cp.outline.len()
                && cp.stories.iter().all(|story| story.graph_uid.is_some())
                && super::decompose::checkpoint_matches(state, &cp.stories))
    }) {
        let _ = request.progress_tx.send(LiveProgress {
            response: format!(
                "Resuming task generation: {} of {} detailed stories already validated.",
                cp.stories.len(),
                cp.outline.len()
            ),
            ..Default::default()
        });
        cp
    } else if let Some(snapshot) = lifecycle_snapshot.as_ref() {
        let (outline, stories) = super::decompose::run(
            &run,
            harness,
            request,
            state,
            snapshot,
            brief,
            resolved_generation_outcomes,
        )
        .map_err(|error| AppError::Other(error.to_string()))?;
        let cp = Checkpoint {
            identity: run.identity.clone(),
            outline,
            stories,
        };
        run.write("checkpoint", &cp)?;
        cp
    } else {
        let mut outline_request = request.clone();
        outline_request.mode = ExecutionMode::ReadOnlyAnalysis;
        let outline = run.validated(
            harness,
            &outline_request,
            "Task outline",
            OUTLINE_ATTEMPTS,
            format!("{base}\n{}\n", TASK_OUTLINE_STEP),
            |text| {
                let outline = decode_outline(text)?;
                validate_outline(brief, &outline)?;
                let manifest = &state.repositories;
                for task in &outline {
                    if task.target_repository.is_empty() {
                        return Err(vec![
                            "Every task outline needs an explicit target_repository".into(),
                        ]);
                    }
                    let id = task.target_repository.as_str();
                    if !manifest.repositories.iter().any(|repo| repo.id == id) {
                        return Err(vec![format!("Unknown target_repository {id}")]);
                    }
                }
                Ok(outline)
            },
        )?;
        let cp = Checkpoint {
            identity: run.identity.clone(),
            outline,
            stories: Vec::new(),
        };
        run.write("checkpoint", &cp)?;
        cp
    };
    let mut planning_revision = state.baseline_planning_revision.clone();
    let publish = |cp: &Checkpoint, planning_revision: &mut String| -> anyhow::Result<()> {
        if let Some(approved) = lifecycle_snapshot.as_ref() {
            let current =
                approved_snapshot(state).map_err(|error| anyhow::anyhow!(error.to_string()))?;
            anyhow::ensure!(
                current.as_ref() == Some(approved),
                "Approved plan or its review changed during task generation"
            );
        }
        anyhow::ensure!(
            crate::artifacts::spec_doc::load(&state.planning_store)? == state.spec_text,
            "Specification changed during generation"
        );
        anyhow::ensure!(
            crate::artifacts::product_docs::active_feature_for_workflow(
                &state.planning_store,
                &state.workflow,
            ) == state.active_feature,
            "Active feature changed during generation"
        );
        anyhow::ensure!(
            serde_json::to_value(crate::core::contract_snapshot::freeze(state)?)?
                == run.identity["batch_contract"],
            "Affected product modules or repository bases changed during generation"
        );
        anyhow::ensure!(
            crate::artifacts::task_docs::load_workflow(&state.planning_store)? == state.workflow,
            "Interview changed during generation"
        );
        if let Some((id, body)) = &state.active_feature {
            let uid = crate::domain::ArtifactIdentity::from_markdown(body)
                .ok()
                .flatten()
                .map(|identity| identity.uid);
            anyhow::ensure!(
                crate::core::planning_work::routing_for_feature(
                    &state.planning_store,
                    id,
                    uid.as_deref()
                )? == task_routing,
                "Task routing changed during generation"
            );
        }
        let batch = crate::core::workflow::TaskBatch {
            brief: brief.clone(),
            specification: state.planning_contract().unwrap_or_default().to_string(),
            feature_id: state.active_feature.as_ref().map(|(id, _)| id.clone()),
            contract: crate::core::contract_snapshot::freeze(state)?,
            repository_git_intents: state
                .active_feature
                .as_ref()
                .and_then(|(id, _)| state.workflow.feature_git_intents.get(id).cloned())
                .or_else(|| {
                    state
                        .active_feature
                        .is_none()
                        .then(|| state.workflow.standalone_task_git_intents.clone())
                })
                .unwrap_or_default(),
            task_routing: task_routing.clone(),
            stories: cp.stories.clone(),
        };
        // Defense in depth at publish: the batch must carry one consistent
        // feature identity across brief, frozen specification and stamp. The
        // prepare-stage guard covers fresh turns; this covers resumes and any
        // refactor that loosens the front door.
        let stamped = batch.feature_id.clone();
        let declared = crate::core::workflow::feature_ids_in(&batch.brief.feature_name);
        if let Some(problem) = crate::core::workflow::brief_target_problem_with_store(
            &declared,
            stamped.as_deref(),
            &|_| true,
            &state.planning_store,
        ) {
            anyhow::bail!("{problem}");
        }
        if let (Some(spec_id), Some(stamped)) = (
            specification_h1_feature_id(&batch.specification),
            stamped.as_ref(),
        ) && spec_id.as_str() != stamped
        {
            anyhow::bail!(
                "Batch specification is the {spec_id} document, but the batch is stamped {stamped}; activate {spec_id} as the active feature and regenerate its stories"
            );
        }
        let (_, revision) = crate::artifacts::task_docs::save_progress_expected(
            &state.planning_store,
            &format!(
                "{:016x}",
                crate::persistence::fnv1a64(&serde_json::to_vec(&run.identity).unwrap_or_default())
            ),
            &batch,
            cp.outline.len(),
            planning_revision,
        )?;
        *planning_revision = revision;
        Ok(())
    };
    publish(&cp, &mut planning_revision)?;
    for i in cp.stories.len()..cp.outline.len() {
        run.remaining(request)?;
        let planned = &cp.outline[i];
        let dependencies: Vec<_> = planned
            .dependencies
            .iter()
            .map(|n| &cp.stories[n - 1])
            .collect();
        let prompt = format!(
            "{base}\n=== APPLICATION GENERATION STEP ===\nWrite ONLY detailed story {} of {}. Return one complete task_stories entry. The application supplies its stable title, purpose and reference mappings from the outline; concentrate on the implementation detail. Preserve the approved dependencies and parent_task_index hierarchy.\n=== APPROVED TASK OUTLINE ===\n{}\n=== CURRENT TASK ===\n{}\n=== COMPLETED DEPENDENCY STORIES ===\n{}\nReuse these interfaces and decisions; do not invent conflicting contracts.\n{}",
            i + 1,
            cp.outline.len(),
            serde_json::to_string_pretty(&cp.outline).unwrap_or_default(),
            serde_json::to_string_pretty(planned).unwrap_or_default(),
            serde_json::to_string_pretty(&dependencies).unwrap_or_default(),
            STORY_CONTRACT
        );
        let story = run.validated(
            harness,
            request,
            &format!("Task {} of {}: {}", i + 1, cp.outline.len(), planned.title),
            STORY_ATTEMPTS,
            prompt,
            |text| story_response(text, planned, i),
        )?;
        cp.stories.push(story);
        run.write("checkpoint", &cp)?;
        publish(&cp, &mut planning_revision)?;
    }
    run.remaining(request)?;
    let final_text = serde_json::json!({"schema_version":1,"assistant_message":format!("Prepared {} implementation-ready task stories, each validated for detail, dependencies and approved scope.", cp.stories.len()),"task_stories":cp.stories}).to_string();
    Ok(TaskGenerationOutcome {
        outcome: HarnessOutcome {
            final_text,
            envelope: None,
            stderr_tail: String::new(),
        },
        planning_revision,
    })
}
