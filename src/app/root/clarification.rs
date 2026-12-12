use super::{KooladeApp, Screen};
use crate::domain::chatlog::{ChatMessage, ChatRole};

mod scheduling;
pub(super) use scheduling::for_snapshot;

pub(super) fn planner_for_changed_active_feature(
    project: &super::session::Project,
) -> Result<Option<(String, u64)>, String> {
    scheduling::for_changed_active_feature(project)
}

pub(super) fn readiness_target(
    project: &super::session::Project,
    feature_uid: &str,
    expected_snapshot_hash: &str,
) -> Result<(String, u64), String> {
    if project
        .planning_work
        .iter()
        .filter(|work| {
            work.parent_uid.is_none()
                && work.kind.starts_task_intent()
                && work.feature_uid.as_deref() == Some(feature_uid)
        })
        .count()
        > 1
    {
        return Err("Readiness reassessment is paused because multiple TaskIntent roots claim this feature. Resolve ownership on the canonical plan card first.".into());
    }
    if project.activity.clarification_planner.is_some() {
        return Err("A readiness assessment is already running.".into());
    }
    let (feature_id, markdown) = project
        .state
        .active_features
        .iter()
        .find(|(_, markdown)| {
            crate::domain::ArtifactIdentity::from_markdown(markdown)
                .ok()
                .flatten()
                .is_some_and(|identity| identity.uid == feature_uid)
        })
        .ok_or_else(|| "The feature changed or is no longer active. Reopen its plan.".to_owned())?;
    let identity = crate::domain::ArtifactIdentity::from_markdown(markdown)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "The feature no longer has a stable identity.".to_owned())?;
    let snapshot = crate::core::lifecycle::plan_snapshot::from_feature_with_author(
        &project.state.planning_store,
        feature_id,
        &identity,
        markdown,
        &crate::core::workflow::feature_contract(markdown),
    )?;
    if snapshot.content_hash != expected_snapshot_hash {
        return Err("The plan changed. Reopen it before reassessing readiness.".into());
    }
    let spec_revision = super::planner_pass::spec_revision_for_markdown(
        &project.state.planning_store,
        feature_uid,
        feature_id,
        markdown,
    )?;
    for_snapshot(project, feature_uid, &spec_revision, true)?
        .ok_or_else(|| "A readiness assessment is already running for this plan.".to_owned())
}

mod defer;
mod fence;
#[cfg(test)]
#[path = "clarification/tests.rs"]
mod tests;

impl KooladeApp {
    pub(super) fn start_clarification_planner(
        &mut self,
        feature_uid: &str,
        plan_revision: u64,
        pass_mode: super::planner_pass::PassMode,
        prepared_harness: Option<Box<dyn crate::harness::AiHarness>>,
        readiness_work_key: Option<String>,
    ) {
        let Screen::Connected(project) = &mut self.screen else {
            return;
        };
        if project.activity.clarification_planner.is_some() {
            return;
        }
        let harness = prepared_harness.unwrap_or_else(|| {
            crate::app::root::configured_harness_for_project(
                &mut self.task_harness,
                Some(crate::persistence::harness_settings::MANAGER),
                &project.state.harness_routes.routes,
            )
        });
        let spec_revision = match super::planner_pass::spec_revision(project, feature_uid) {
            Ok(revision) => revision,
            Err(error) => {
                self.toasts.warning(format!(
                    "Planner readiness could not be bound to the current feature snapshot: {error}"
                ));
                return;
            }
        };
        let planner = super::planner_pass::ClarificationPlanner::start(
            project,
            feature_uid.to_owned(),
            plan_revision,
            pass_mode,
            harness,
        );
        project.activity.clarification_planner = Some(planner);
        project.activity.clarification_planner_identity =
            Some((feature_uid.to_owned(), plan_revision, spec_revision.clone()));
        project.activity.readiness_planner_work =
            readiness_work_key.map(|key| (key, feature_uid.to_owned(), spec_revision));
        project.live_progress = crate::harness::LiveProgress {
            activity: Some("Planner is reassessing clarification and readiness…".into()),
            ..Default::default()
        };
    }

    pub(super) fn answer_clarification(
        &mut self,
        uid: &str,
        expected_revision: u64,
        answer: &str,
        selected_option: Option<&str>,
    ) {
        let Screen::Connected(project) = &mut self.screen else {
            return;
        };
        if project.active_turn.is_some() {
            self.toasts
                .warning("Finish the active planning turn before answering this clarification.");
            return;
        }
        let store = crate::core::planning::QuestionStore::new(&project.state.planning_store);
        let (mut question, record_revision) = match store.load(uid) {
            Ok(question) => question,
            Err(error) => {
                self.toasts
                    .danger(format!("Could not load clarification: {error}"));
                return;
            }
        };
        if question.revision != expected_revision {
            self.toasts.warning(
                "This clarification changed in another session. Refresh it before answering.",
            );
            return;
        }
        let planning_revision =
            match fence::current_question_planning_revision(project, &store, &question) {
                Ok(revision) => revision,
                Err(error) => {
                    self.toasts.warning(format!(
                    "This clarification is stale or its current plan cannot be verified: {error}"
                ));
                    return;
                }
            };
        let answer = (!answer.trim().is_empty()).then_some(answer);
        let answered_by = project.state.effective_user().name;
        let answered_by = if answered_by.trim().is_empty() {
            "(guest)"
        } else {
            &answered_by
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .min(u64::MAX as u128) as u64;
        let plan_revision = question.plan_revision;
        let declined = answer.is_none() && selected_option.is_none();
        let reconciliation = if declined {
            crate::core::planning::decline_question(
                &mut question,
                expected_revision,
                plan_revision,
                answered_by,
                now_ms,
            )
        } else {
            crate::core::planning::reconcile_answer(
                &mut question,
                expected_revision,
                plan_revision,
                answer,
                selected_option,
                answered_by,
                now_ms,
            )
        };
        if let Err(error) = reconciliation {
            self.toasts
                .warning(format!("Clarification could not be answered: {error}"));
            return;
        }
        let (readiness, next_planning_revision) = {
            let _writer = crate::core::writer_gate::acquire();
            let readiness = match store.save_question_and_reassess(
                &question,
                record_revision,
                &planning_revision,
            ) {
                Ok(readiness) => readiness,
                Err(error) => {
                    self.toasts.warning(format!(
                        "Clarification changed before the answer was saved: {error}"
                    ));
                    return;
                }
            };
            let revision = match project.state.planning_store.revision() {
                Ok(revision) => revision,
                Err(error) => {
                    self.toasts.warning(format!(
                        "Clarification was saved, but its project revision could not be refreshed; no follow-up planning turn was started: {error}"
                    ));
                    return;
                }
            };
            (readiness, revision)
        };
        project.state.baseline_planning_revision = next_planning_revision;
        if !declined {
            let next_plan_revision = match plan_revision.checked_add(1) {
                Some(revision) => revision,
                None => {
                    self.toasts.warning("The answer was saved, but the planning revision is exhausted; no follow-up Planner pass was started.");
                    return;
                }
            };
            project.activity.pending_clarification_planner =
                Some((question.feature_uid.clone(), next_plan_revision));
        }
        let readiness_message = match readiness {
            Some(crate::core::planning::ReadinessResult::Ready) => {
                "The recorded planning readiness checklist is complete.".to_owned()
            }
            Some(crate::core::planning::ReadinessResult::NeedsWork {
                blockers,
                unassessed,
                untraced_requirements,
                missing_acceptance_tests,
            }) => format!(
                "Readiness still needs work: {} blocking questions, {} unassessed areas, {} untraced requirements, missing acceptance tests: {}.",
                blockers.len(),
                unassessed.len(),
                untraced_requirements.len(),
                if missing_acceptance_tests { "yes" } else { "no" }
            ),
            Some(crate::core::planning::ReadinessResult::PlanningStalled { .. }) => {
                "Planning readiness is stalled; review its repeated no-progress evidence.".into()
            }
            Some(crate::core::planning::ReadinessResult::InvalidEvidence { reasons }) => {
                format!("Readiness evidence is invalid: {}", reasons.join("; "))
            }
            None => {
                "No readiness checklist is recorded for this plan; it remains unready until the planner records assessment evidence.".into()
            }
        };
        let mut message_text = answer.unwrap_or_default().trim().to_owned();
        if let Some(option_id) = selected_option
            && let Some(option) = question
                .options
                .iter()
                .find(|option| option.id == option_id)
        {
            if !message_text.is_empty() {
                message_text.push('\n');
            }
            message_text.push_str(&format!("Selected {}: {}", option.id, option.label));
        }
        if message_text.is_empty() {
            message_text = "I declined to choose an option.".into();
        }
        project.task_chats.ensure_loaded(&project.chat_slug);
        let key = format!("clarification:{uid}");
        if let Err(error) = project.task_chats.append(
            &project.chat_slug,
            &key,
            vec![
                ChatMessage::new(ChatRole::User, &message_text, Some(key.clone())),
                ChatMessage::new(ChatRole::System, &readiness_message, Some(key.clone())),
            ],
        ) {
            self.toasts.warning(format!(
                "Answer saved, but the clarification thread could not be updated: {error}"
            ));
        } else {
            if readiness_message
                .starts_with("The recorded planning readiness checklist is complete")
            {
                self.toasts
                    .success(format!("Clarification answer saved. {readiness_message}"));
            } else {
                self.toasts
                    .warning(format!("Clarification answer saved. {readiness_message}"));
            }
        }
        if !declined {
            let follow_up = format!(
                "Reconcile the user's recorded answer to clarification {uid} for feature {}.\n\nQuestion: {}\nAnswer: {}\n\nTreat the answer as explicit product intent. Update the feature decisions/specification with the answer, reassess material ambiguity and acceptance-test traceability, and raise only materially new follow-up questions. Do not change phase or approve the feature.",
                question.feature_uid, question.question, message_text
            );
            self.start_turn_with_purpose(&follow_up, crate::core::workflow::TurnPurpose::Interview);
            if let Screen::Connected(project) = &mut self.screen
                && project.active_turn.is_none()
            {
                project.activity.pending_clarification_planner = None;
            }
        }
    }
}
