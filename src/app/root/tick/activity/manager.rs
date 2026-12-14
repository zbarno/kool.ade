use super::*;

mod recovery;
mod result;

pub(super) fn advance(
    project: &mut crate::app::session::Project,
    harness_cache: &mut Option<Box<dyn crate::harness::AiHarness>>,
) {
    let recovery_checkpoint = recovery::advance_pending(project);
    if project.activity.manager.is_none() && project.activity.manager_history_error.is_some() {
        return;
    }
    let mut result = None;
    if let Some(manager) = &project.activity.manager {
        for _ in 0..64 {
            let Some(progress) = manager.progress() else {
                break;
            };
            project.activity.manager_progress.update(progress);
        }
        result = manager.result();
    }
    let defer_pending_dispatch = match result {
        Some(result) => result::finish(project, result),
        None => false,
    };

    if defer_pending_dispatch {
        return;
    }
    if project.activity.manager_history_error.is_some() {
        return;
    }
    let now = Instant::now();
    if crate::app::manager::patrol_note_due(
        project.active_implementations.len(),
        project.activity.pending.len(),
        project.activity.last_update,
        project.activity.last_patrol_note,
        now,
    ) {
        project.activity.pending.push("The worker is still running. No completion is confirmed; review the current task states and help the user with the next eligible planning decision without inventing progress.".into());
        project.activity.last_patrol_note = Some(now);
    }
    if recovery_checkpoint.is_none()
        && !crate::app::manager::patrol_manager_due(
            project.active_turn.is_some(),
            project.activity.manager.is_some(),
            project.activity.pending.len(),
            project.activity.last_update,
            now,
        )
    {
        return;
    }

    project.bind_task_conversation_identities();
    project.task_chats.refresh_now(&project.chat_slug);
    project
        .activity
        .pending
        .extend(project.task_chats.take_updates());
    let events = recovery_checkpoint.as_ref().map_or_else(
        || project.activity.pending.clone(),
        |checkpoint| {
            checkpoint
                .events
                .iter()
                .map(|event| event.text.clone())
                .collect()
        },
    );
    if events.is_empty() {
        return;
    }
    let reason = events
        .iter()
        .take(3)
        .map(|event| crate::core::context_build::clip(event.lines().next().unwrap_or(event), 100))
        .collect::<Vec<_>>()
        .join(" · ");
    let harness = crate::app::root::configured_harness_for_project(
        harness_cache,
        Some(crate::persistence::harness_settings::MANAGER),
        &project.state.harness_routes.routes,
    );
    let route_label = harness.label();
    let baseline_review = recovery_checkpoint.as_ref().map_or_else(
        || project.activity.pending_baseline_review.clone(),
        |checkpoint| {
            Some(crate::app::manager::BaselineReviewRequest {
                review_id: checkpoint.baseline_review_id.clone()?,
                repository_id: checkpoint.baseline_repository_id.clone()?,
            })
        },
    );
    let binding = harness.capability_refresh_binding();
    let checkpoint = match recovery_checkpoint.as_ref() {
        Some(checkpoint) => checkpoint.clone(),
        None => match crate::domain::ManagerEventCheckpointV1::from_messages(
            &events,
            binding,
            baseline_review
                .as_ref()
                .map(|review| review.review_id.clone()),
            baseline_review
                .as_ref()
                .map(|review| review.repository_id.clone()),
        ) {
            Ok(checkpoint) => checkpoint,
            Err(error) => {
                project.activity.last_manager_error = Some(format!(
                    "Manager event batch could not be checkpointed: {error}"
                ));
                project.activity.last_update = Some(now);
                return;
            }
        },
    };
    let run_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let route_blocker = harness.route_blocker();
    let outcome = if route_blocker.is_some() {
        crate::domain::ManagerRunOutcomeV1::Queued
    } else {
        crate::domain::ManagerRunOutcomeV1::Started
    };
    let start_event = crate::domain::ManagerRunEventV1 {
        run_id: run_id.clone(),
        sequence: 1,
        outcome,
        checkpoint: Some(checkpoint.clone()),
        checkpoint_cursor: checkpoint.cursor,
        checkpoint_sha256: checkpoint.sha256.clone(),
        retry_after_unix_ms: route_blocker
            .as_ref()
            .map(|_| crate::persistence::harness_settings::current_unix_ms().saturating_add(5_000)),
    };
    let start_text = if let Some(blocker) = &route_blocker {
        format!("Manager is waiting for its selected route: {blocker}")
    } else {
        format!(
            "Manager check started for {} event(s): {reason}",
            events.len()
        )
    };
    if let Err(error) = project.persist_manager_run_event(start_event, start_text) {
        project.activity.last_manager_error = Some(format!(
            "Manager events remain queued because their durable checkpoint could not be saved: {error}"
        ));
        project.activity.last_update = Some(now);
        return;
    }
    if recovery_checkpoint.is_none() {
        project.activity.pending.drain(..events.len());
        project.activity.pending_baseline_review = None;
    }
    project.activity.last_update = Some(now);
    project.activity.manager_progress = crate::harness::LiveProgress {
        activity: Some(if route_blocker.is_some() {
            "Recovering selected Manager capability proof".into()
        } else {
            format!("Checking the project board via {route_label}")
        }),
        selected_route: Some(route_label),
        ..Default::default()
    };
    if route_blocker.is_some() {
        return;
    }
    project.activity.manager_recovery_replay = recovery_checkpoint.is_some();
    project.activity.manager = Some(crate::app::manager::Manager::start_supervised(
        project,
        &events,
        baseline_review,
        harness,
        run_id,
        checkpoint,
    ));
}

#[cfg(test)]
mod tests;
