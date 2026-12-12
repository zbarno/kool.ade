use super::*;

mod scoped_task;
pub(super) use scoped_task::scoped_task_key;

impl KooladeApp {
    pub(super) fn start_turn(&mut self, text: &str) {
        self.start_turn_with_purpose(text, crate::core::workflow::TurnPurpose::Interview);
    }

    pub(super) fn start_turn_with_purpose(
        &mut self,
        text: &str,
        purpose: crate::core::workflow::TurnPurpose,
    ) {
        self.start_turn_for_feature(text, purpose, None);
    }

    pub(super) fn start_comparison_turn(&mut self, feature_id: &str) {
        let request = format!("Compare plans for feature {feature_id}.");
        self.start_turn_for_feature(
            &request,
            crate::core::workflow::TurnPurpose::ComparePlans,
            Some(feature_id),
        );
    }

    pub(super) fn start_turn_for_feature(
        &mut self,
        text: &str,
        purpose: crate::core::workflow::TurnPurpose,
        comparison_feature: Option<&str>,
    ) {
        self.start_turn_for_work(text, purpose, comparison_feature, None);
    }

    pub(super) fn start_turn_for_work(
        &mut self,
        text: &str,
        purpose: crate::core::workflow::TurnPurpose,
        comparison_feature: Option<&str>,
        work_key: Option<String>,
    ) {
        self.start_turn_for_work_using(text, purpose, comparison_feature, work_key, None);
    }

    pub(super) fn start_turn_for_work_using(
        &mut self,
        text: &str,
        purpose: crate::core::workflow::TurnPurpose,
        comparison_feature: Option<&str>,
        work_key: Option<String>,
        selected: Option<Box<dyn crate::harness::AiHarness>>,
    ) {
        let Screen::Connected(project) = &mut self.screen else {
            return;
        };
        if project.active_turn.is_some() {
            return;
        }
        project.activity.manager = None;
        // A new planning turn belongs to the main planning flow. A task chat
        // selected earlier must not capture its progress or completion.
        project.task_chats.active = None;
        project.bind_task_conversation_identities();
        let task_context = project.task_interaction_context_for_request(text);
        // Main Chat is retained as history only; planning turns are grounded
        // in board state and task context, never its transcript.
        let recent = Vec::new();
        let is_project_planning_turn = work_key.is_none();
        let key = work_key.unwrap_or_else(|| {
            format!(
                "planning:{}",
                ChatMessage::new(ChatRole::User, text, None).id
            )
        });
        let existing = project.planning_work.iter().any(|work| work.key == key);
        if !existing {
            let mut work = crate::core::planning_work::Work::new(
                key.clone(),
                format!("Plan {}", crate::core::context_build::clip(text, 100)),
                text.into(),
                "Planning in progress".into(),
            );
            if is_project_planning_turn {
                work.kind = crate::core::planning_work::WorkKind::ProjectPlanning;
            }
            if purpose == crate::core::workflow::TurnPurpose::Question {
                work.kind = crate::core::planning_work::WorkKind::Question;
            }
            if work.kind.starts_task_intent() {
                work.task_intent_uid = Some(work.uid.clone());
            }
            if key.starts_with("plan-confirmation-changes:") {
                work.kind = crate::core::planning_work::WorkKind::PlanReviewDisposition;
                work.title = "Revise plan from user feedback".into();
                work.detail =
                    format!("User requested changes to the current plan candidate.\n\n{text}");
                if let Some(feature_id) = comparison_feature {
                    work.feature_id = Some(feature_id.to_owned());
                    work.feature_uid = project
                        .state
                        .active_features
                        .iter()
                        .find(|(id, _)| id == feature_id)
                        .and_then(|(_, markdown)| {
                            crate::domain::ArtifactIdentity::from_markdown(markdown)
                                .ok()
                                .flatten()
                        })
                        .map(|identity| identity.uid);
                }
            }
            project.planning_work.push(work);
            if let Err(error) = project.save_planning_work() {
                project.planning_work.pop();
                self.toasts
                    .danger(format!("Cannot record planning work: {error}"));
                return;
            }
        }
        let work = project
            .planning_work
            .iter()
            .find(|work| work.key == key)
            .cloned();
        let mut work_guidance = work
            .as_ref()
            .filter(|work| work.key.starts_with("task:manager-plan-repair:"))
            .map(|_| {
                "Manager-directed repair of an independent plan finding. Use the exact finding, counterexample, and evidence in this task. Preserve the user's original goal and approved intent; do not guess at product decisions. Update only the identified feature specification. Any candidate change must be confirmed again by the user before review or task generation."
                    .to_owned()
            })
            .or_else(|| {
                work.as_ref()
                    .filter(|work| work.key.starts_with("plan-confirmation-changes:"))
                    .map(|_| {
                        "The user explicitly requested changes to this unconfirmed plan candidate. Ask for their specific direction before editing. Preserve the original goal and scope where possible. Never interpret this request as plan confirmation or permission to generate tasks; any revised candidate requires a separate explicit confirmation and independent review.".to_owned()
                    })
            })
            .or_else(|| {
                work.as_ref().map(|work| {
                    format!("{} — {}", work.kind.label(), work.kind.planning_guidance())
                })
            })
            .unwrap_or_else(|| "Feature".into());
        let activity = match purpose {
            crate::core::workflow::TurnPurpose::GenerateTasks => "Generating implementation tasks…",
            crate::core::workflow::TurnPurpose::ReviewForGeneration => {
                "Reviewing the approved specification…"
            }
            _ if work
                .as_ref()
                .is_some_and(|work| work.kind == crate::core::planning_work::WorkKind::Bug) =>
            {
                "Building context for bug triage…"
            }
            _ => "Building project context…",
        };
        let mut state = project.state.clone();
        if purpose == crate::core::workflow::TurnPurpose::Interview
            && let Some(card) = work.as_ref()
            && card.kind == crate::core::planning_work::WorkKind::PlanConfirmation
            && let Some(feature_id) = comparison_feature
        {
            match super::plan_confirmation_sync::assessed_feature(&state, card, feature_id) {
                Ok(feature) => {
                    if feature.1.len() > crate::core::task_conversation::MAX_LINKED_FEATURE_BYTES {
                        self.toasts.warning(format!(
                            "The assessed feature {} exceeds the {}-byte interview limit. Reopen this plan card and reduce the feature document before retrying.",
                            feature.0,
                            crate::core::task_conversation::MAX_LINKED_FEATURE_BYTES
                        ));
                        return;
                    }
                    let heading = feature
                        .1
                        .lines()
                        .find_map(|line| line.strip_prefix("# "))
                        .unwrap_or(feature_id);
                    work_guidance.push_str(&format!(
                        " For this assessed card, copy {heading:?} exactly into interview.featureName, including its feature ID. If the brief is complete, return interview.readyForTasks and a document_updates entry for feature:{feature_id} with its full current content and typed status ready."
                    ));
                    state.active_feature = Some(feature);
                }
                Err(error) => {
                    self.toasts.warning(error);
                    return;
                }
            }
        }
        project.active_planning_work = Some(key.clone());
        let inputs = crate::core::turn::TurnInputs {
            state,
            user_message: format!(
                "Task kind and guidance: {work_guidance}. User request: {text}\n\n{task_context}\n\n[Application project context: active task worker={:?}; auto queue running={}; task count={}; recent task states={:?}. Continue managing the project and engaging this user while the isolated worker handles implementation. Do not claim to steer or stop a worker through prose; task controls manage that. Planning answers may update the specification normally.]",
                project.active_implementations.keys().collect::<Vec<_>>(),
                project.queue.running,
                project.implementation_states.len(),
                project
                    .implementation_states
                    .iter()
                    .rev()
                    .take(5)
                    .map(|(ticket, state)| (ticket, state.status.label()))
                    .collect::<Vec<_>>()
            ),
            recent_chat: recent,
            purpose,
            comparison_feature: comparison_feature.map(str::to_owned),
            specification_chat: None,
        };
        let work_type = work.as_ref().map(|work| work.kind.harness_route_category());
        let task_routes = work
            .as_ref()
            .map(|work| work.routing_overrides.clone())
            .unwrap_or_default();
        let scoped_task = scoped_task_key(work.as_ref(), &key);
        let harness = selected.unwrap_or_else(|| {
            crate::app::root::configured_harness_for_project_task(
                &mut self.task_harness,
                work_type,
                &project.state.harness_routes.routes,
                &task_routes,
            )
        });
        let route_label = harness.label();
        let ctrl = TurnController::start_scoped(inputs, harness, scoped_task);
        project.active_turn = Some(std::rc::Rc::new(ctrl));
        project.live_progress = crate::harness::LiveProgress {
            activity: Some(format!("{activity} via {route_label}")),
            selected_route: Some(route_label),
            ..Default::default()
        };
    }

    pub(super) fn disconnect(&mut self) {
        self.pending_feature_generation = None;
        if let Screen::Connected(p) = &mut self.screen {
            for ctrl in p.active_implementations.values() {
                ctrl.request_cancel();
            }
            if p.active_turn.is_some() {
                if let Some(ctrl) = &p.active_turn {
                    ctrl.request_cancel();
                }
                self.toasts
                    .warning(format!("Turn aborted; disconnected from {}", p.state.title));
            }
        }
        self.dialog = None;
        self.screen = Screen::Welcome;
    }

    /// Workspace menu 'Open workspace': spawn a DETACHED sibling Koolade
    /// process that boots to the initial (Welcome) screen.
    ///
    /// Deliberate contract contrast with [`Self::disconnect`]: this hands
    /// out a second window and touches NONE of this session — no
    /// `request_cancel` on the active turn or implementations, no
    /// `screen`/`dialog`/`synth`/`queue` mutation. Spawn + toast only.
    pub fn open_workspace(&mut self) {
        let target: Result<std::path::PathBuf, String> = self
            .spawn_target_override
            .clone()
            .map(Ok)
            .unwrap_or_else(crate::app::spawn::resolve_self_executable);
        match target {
            Ok(bin) => match crate::app::spawn::spawn_sibling(&bin) {
                Ok(()) => self.toasts.info("Opening a new Kool.ad/e window"),
                Err(message) => self.toasts.warning(message),
            },
            Err(message) => self.toasts.warning(message),
        }
    }

    pub(super) fn copy_spec_to_clipboard(&mut self) {
        let Screen::Connected(p) = &self.screen else {
            return;
        };
        let text = p
            .live_progress
            .specification
            .as_deref()
            .or(p.state.spec_text.as_deref())
            .unwrap_or_default()
            .to_owned();
        super::clipboard::put(&text);
        self.toasts.info(format!(
            "Copied {} characters to clipboard",
            text.chars().count()
        ));
    }
}
