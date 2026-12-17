macro_rules! executable_workflow_surface_methods {
    () => {
        fn workflow_project_id(&self) -> Option<uuid::Uuid> {
            match &self.screen {
                Screen::Connected(project) => Some(project.state.planning_store.project_id),
                Screen::Welcome => None,
            }
        }

        #[cfg(target_os = "linux")]
        fn workflow_runtime_capability(
            &self,
            reference: &str,
        ) -> Option<crate::ui::task_detail::RuntimeCapabilityView> {
            let Screen::Connected(project) = &self.screen else {
                return None;
            };
            details::runtime_capability::for_ticket(project, reference)
        }
        #[cfg(target_os = "linux")]
        fn workflow_scenario_proposal(
            &self,
            task: uuid::Uuid,
            execution: uuid::Uuid,
        ) -> Option<(String, crate::ui::task_detail::RuntimeQaScenarioProposal)> {
            let Screen::Connected(project) = &self.screen else {
                return None;
            };
            let request = crate::app::root::tick::activity::runtime_qa::recorded_workflow_request(
                project, task, execution,
            )
            .ok()?;
            let revision = request.workflow_subject.as_ref()?.manifest_revision;
            let active_worker = crate::app::root::executable_workflow::runtime_qa_worker_matches(
                project,
                task,
                execution,
                &request.qa_run_id,
            );
            Some((
                format!("workflow-run/{task}/{}", request.qa_run_id),
                details::runtime_qa_scenario_proposal::for_request(
                    project,
                    &request,
                    revision,
                    None,
                    details::runtime_qa_scenario_proposal::RetryEligibility::default(),
                    active_worker,
                )?,
            ))
        }
        fn workflow_group_members(
            &self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
            node: &str,
            digest: &str,
        ) -> Result<
            std::collections::BTreeMap<
                String,
                crate::core::executable_workflow::feature::GroupMember,
            >,
            String,
        > {
            let Screen::Connected(project) = &self.screen else {
                return Err("Project is unavailable.".into());
            };
            crate::core::executable_workflow::feature::group_members(
                &project.state.planning_store,
                key,
                execution,
                node,
                digest,
            )
            .map_err(|err| err.to_string())
        }
        fn workflow_artifact(
            &self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
            node: &str,
            digest: &str,
        ) -> Result<String, String> {
            let Screen::Connected(project) = &self.screen else {
                return Err("Project is unavailable.".into());
            };
            crate::core::executable_workflow::feature::read_presentation(
                &project.state.planning_store,
                key,
                execution,
                node,
                digest,
            )
            .map_err(|e| e.to_string())
        }

        fn workflow_child_usage(
            &self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
        ) -> Result<crate::core::executable_workflow::usage::children::History, String> {
            let Screen::Connected(project) = &self.screen else {
                return Err("Project is unavailable.".into());
            };
            crate::core::executable_workflow::usage::children::load(
                &project.state.planning_store,
                key,
                execution,
            )
            .map_err(|error| error.to_string())
        }

        fn workflow_provider_usage(
            &self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
        ) -> Result<Vec<crate::core::executable_workflow::usage::AttemptUsage>, String> {
            let Screen::Connected(project) = &self.screen else {
                return Err("Project is unavailable.".into());
            };
            crate::core::executable_workflow::usage::load(
                &project.state.planning_store,
                key,
                execution,
            )
            .map_err(|error| error.to_string())
        }

        #[cfg(target_os = "linux")]
        fn set_workflow_paused(
            &mut self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
            observed: u64,
            pause: bool,
        ) -> Result<(), String> {
            let Screen::Connected(project) = &mut self.screen else {
                return Err("Project is unavailable.".into());
            };
            super::executable_workflow::control::set_paused(
                project, key, execution, observed, pause,
            )
            .map_err(|e| e.to_string())
        }

        #[cfg(target_os = "linux")]
        fn request_workflow_revision(
            &mut self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
            reason: &str,
        ) -> Result<(), String> {
            let Screen::Connected(project) = &mut self.screen else {
                return Err("Project is unavailable.".into());
            };
            super::executable_workflow::revision_author::request(
                project,
                &mut self.task_harness,
                key,
                execution,
                reason,
            )
            .map_err(|error| error.to_string())
        }

        #[cfg(target_os = "linux")]
        fn retry_workflow_qa(
            &mut self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
        ) -> Result<(), String> {
            let Screen::Connected(project) = &mut self.screen else {
                return Err("Project is unavailable.".into());
            };
            super::executable_workflow::runtime_qa_retry::request(project, key, execution)
                .map_err(|error| error.to_string())
        }

        #[cfg(target_os = "linux")]
        fn request_workflow_replan(
            &mut self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
            reason: &str,
        ) -> Result<(), String> {
            let Screen::Connected(project) = &mut self.screen else {
                return Err("Project is unavailable.".into());
            };
            super::executable_workflow::request_replan(project, key, execution, reason)
                .map_err(|error| error.to_string())
        }

        #[cfg(target_os = "linux")]
        fn request_workflow_replan_with_branches(
            &mut self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
            reason: &str,
            source: &str,
            destination: &str,
        ) -> Result<(), String> {
            let Screen::Connected(project) = &mut self.screen else {
                return Err("Project is unavailable.".into());
            };
            let work = crate::core::planning_work::load_one(
                &project.state.planning_store,
                key.task_intent,
            )
            .map_err(|error| error.to_string())?;
            let current = work
                .git_intents
                .get("root")
                .ok_or("Missing current Git assignment.")?;
            let intent = super::planning_work::git_intent::approve_for_work(
                project,
                &current.repository_id,
                source,
                destination,
                current.publication_mode,
                None,
                None,
            )
            .map_err(|error| error.to_string())?;
            super::executable_workflow::request_replan_with_intent(
                project,
                key,
                execution,
                reason,
                Some(intent),
            )
            .map_err(|error| error.to_string())
        }

        #[cfg(target_os = "linux")]
        fn discard_workflow_replan(
            &mut self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
        ) -> Result<(), String> {
            let Screen::Connected(project) = &mut self.screen else {
                return Err("Project is unavailable.".into());
            };
            super::executable_workflow::discard_replan(project, key, execution)
                .map_err(|error| error.to_string())
        }

        fn workflow_revision_preview(
            &self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
        ) -> Result<Option<crate::core::executable_workflow::revisions::RevisionPreview>, String> {
            let Screen::Connected(project) = &self.screen else {
                return Err("Project is unavailable.".into());
            };
            crate::core::executable_workflow::revisions::preview(
                &project.state.planning_store,
                key,
                execution,
            )
            .map_err(|error| error.to_string())
        }

        #[cfg(target_os = "linux")]
        fn approve_workflow_revision(
            &mut self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
            subject: &str,
        ) -> Result<(), String> {
            let Screen::Connected(project) = &mut self.screen else {
                return Err("Project is unavailable.".into());
            };
            // A paused journal can still accept a previously dispatched effect.
            // Wait for its local worker to settle before approving replacement.
            super::executable_workflow::approve_revision(project, key, execution, subject)
                .map_err(|error| error.to_string())
        }

        fn workflow_history(
            &self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
        ) -> Result<Vec<crate::core::executable_workflow::ObservedEvent>, String> {
            let Screen::Connected(project) = &self.screen else {
                return Err("Project is unavailable.".into());
            };
            crate::core::executable_workflow::WorkflowJournal::open(
                &project.state.planning_store,
                key,
                execution,
            )
            .and_then(|journal| journal.read())
            .map_err(|error| error.to_string())
        }

        #[cfg(target_os = "linux")]
        fn workflow_publication_readiness(
            &self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
            subject: &str,
        ) -> Result<(String, bool), String> {
            let Screen::Connected(project) = &self.screen else {
                return Err("Project is unavailable.".into());
            };
            crate::core::lifecycle::LifecycleStore::new(&project.state.planning_store)
                .workflow_pr_readiness(key, execution, subject)
                .map_err(|error| error.to_string())
        }
        #[cfg(target_os = "linux")]
        fn authorize_workflow_publication(
            &self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
            subject: &str,
            scope: &str,
        ) -> Result<(), String> {
            let Screen::Connected(project) = &self.screen else {
                return Err("Project is unavailable.".into());
            };
            crate::core::lifecycle::LifecycleStore::new(&project.state.planning_store)
                .authorize_workflow_pr(key, execution, subject, scope)
                .map_err(|error| error.to_string())
        }
        fn reviewed_workflow_plan(
            &self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
            subject: &str,
        ) -> Result<String, String> {
            let Screen::Connected(project) = &self.screen else {
                return Err("Project is unavailable.".into());
            };
            crate::core::executable_workflow::feature::reviewed_presentation(
                &project.state.planning_store,
                key,
                execution,
                subject,
            )
            .map_err(|e| e.to_string())
        }

        #[cfg(target_os = "linux")]
        fn approve_workflow_plan(
            &mut self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
            node: &str,
            subject: &str,
        ) -> Result<(), String> {
            let Screen::Connected(project) = &mut self.screen else {
                return Err("Project is unavailable.".into());
            };
            crate::core::executable_workflow::feature::approve(
                &project.state.planning_store,
                key,
                execution,
                node,
                subject,
            )
            .map_err(|e| e.to_string())?;
            super::executable_workflow::resume_after_approval(project, key);
            Ok(())
        }

        #[cfg(target_os = "linux")]
        fn approve_discovery_report(
            &mut self,
            key: crate::core::executable_workflow::DefinitionKey,
            execution: uuid::Uuid,
            subject: &str,
        ) -> Result<(), String> {
            let Screen::Connected(project) = &mut self.screen else {
                return Err("Project is unavailable.".into());
            };
            super::executable_workflow::confirm(project, key, execution, subject)
                .map_err(|error| error.to_string())
        }

        fn workflow_versions(
            &self,
            key: crate::core::executable_workflow::DefinitionKey,
        ) -> Result<Vec<std::num::NonZeroU32>, String> {
            let Screen::Connected(project) = &self.screen else {
                return Ok(Vec::new());
            };
            crate::core::executable_workflow::revisions::versions(
                &project.state.planning_store,
                key,
            )
            .map_err(|error| error.to_string())
        }
        fn workflow_executions(
            &self,
            key: crate::core::executable_workflow::DefinitionKey,
        ) -> Result<Vec<uuid::Uuid>, String> {
            let Screen::Connected(project) = &self.screen else {
                return Ok(Vec::new());
            };
            crate::core::executable_workflow::revisions::executions(
                &project.state.planning_store,
                key,
            )
            .map_err(|error| error.to_string())
        }
        fn planned_workflow(
            &self,
            key: crate::core::executable_workflow::DefinitionKey,
        ) -> Result<Option<crate::core::executable_workflow::StoredDefinition>, String> {
            let Screen::Connected(project) = &self.screen else {
                return Ok(None);
            };
            match crate::core::executable_workflow::StoredDefinition::load(
                &project.state.planning_store,
                key,
            ) {
                Ok(definition) => Ok(Some(definition)),
                Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
                    if source.kind() == std::io::ErrorKind::NotFound =>
                {
                    Ok(None)
                }
                Err(error) => Err(error.to_string()),
            }
        }
    };
}
pub(super) use executable_workflow_surface_methods;
