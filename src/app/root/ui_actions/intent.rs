use super::super::{Dialog, KooladeApp, Screen};
use crate::ui::{HeaderAction, Intent, Surface};

impl KooladeApp {
    pub(super) fn apply_user_intent(&mut self, intent: Intent) {
        if let Some((id, candidate_hash)) = &intent.request_feature_changes {
            self.request_feature_changes(
                id,
                candidate_hash,
                crate::ui::FeatureChangePurpose::UserRequested,
            );
            return;
        }
        if let Some(id) = &intent.approve_feature {
            if let Screen::Connected(project) = &mut self.screen {
                project.remember_chat(vec![crate::domain::ChatMessage::new(
                    crate::domain::ChatRole::System,
                    format!("Open {id}'s review card on the Kanban to read and approve its current specification."),
                    None,
                )]);
            }
            return;
        }
        if intent.implement_tasks {
            if self.implementation_offer() {
                super::super::requested_action::start_next(self);
            }
            return;
        }
        if intent.generate_tasks {
            if let Screen::Connected(project) = &mut self.screen {
                project.remember_chat(vec![crate::domain::ChatMessage::new(
                    crate::domain::ChatRole::System,
                    "Start task generation from the approved feature's Generate tasks card on the Kanban.",
                    None,
                )]);
            }
            return;
        }
        if intent.cancel {
            self.pending_feature_generation = None;
            if let Screen::Connected(project) = &mut self.screen
                && let Some(controller) = &project.active_turn
            {
                controller.request_cancel();
                self.toasts.warning("Cancellation requested…");
            }
            return;
        }
        if intent.send {
            let taken = match &mut self.screen {
                Screen::Connected(project) => std::mem::take(&mut project.draft),
                Screen::Welcome => return,
            };
            let text = taken.trim();
            if !text.is_empty() {
                self.start_turn(text);
            }
        }
    }

    pub(super) fn apply_header_action(&mut self, action: HeaderAction) {
        match action {
            HeaderAction::Refresh => {
                if let Screen::Connected(project) = &mut self.screen {
                    project.last_pr_refresh = None;
                    project.refresh_git();
                    project.refresh_implementations();
                    project.task_documents = crate::artifacts::task_docs::load_board(
                        &project.state.planning_store,
                        &project.state.workflow,
                    );
                    self.toasts.info("Git state refreshed");
                }
            }
            HeaderAction::RefreshPublishedSpec => {
                if let Screen::Connected(project) = &mut self.screen {
                    match project.state.refresh_published_spec_with_reconciliation() {
                        Ok(()) => {
                            project.last_pr_refresh = None;
                            project.refresh_git();
                            project.refresh_implementations();
                            project.task_documents = crate::artifacts::task_docs::load_board(
                                &project.state.planning_store,
                                &project.state.workflow,
                            );
                            self.toasts.info("Published specification refreshed");
                        }
                        Err(error) => self
                            .toasts
                            .warning(format!("Published specification refresh failed: {error}")),
                    }
                }
            }
            HeaderAction::Import => {
                self.dialog = Some(Dialog::Import(super::super::DlgImport::new()))
            }
            HeaderAction::McpServers => {
                if let Screen::Connected(project) = &self.screen {
                    self.dialog = Some(Dialog::Mcp(super::super::DlgMcp::from_project(project)));
                }
            }
            HeaderAction::CopySpec => self.copy_spec_to_clipboard(),
            HeaderAction::OpenWorkspace => self.open_workspace(),
            HeaderAction::Disconnect => self.disconnect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn specification_cancel_cannot_cancel_a_manager_patrol() {
        let mut app = crate::app::root::board_tests::fixture();
        if let Screen::Connected(project) = &mut app.screen {
            project.activity.manager = Some(crate::app::manager::Manager::completed_for_test(Err(
                "test result is intentionally not polled".into(),
            )));
            project.activity.manager_progress.activity = Some("Manager is checking".into());
        } else {
            unreachable!();
        }
        let intent = Intent {
            cancel: true,
            ..Default::default()
        };
        app.apply_user_intent(intent);
        let Screen::Connected(project) = &app.screen else {
            unreachable!();
        };
        assert!(project.activity.manager.is_some());
        assert_eq!(
            project.activity.manager_progress.activity.as_deref(),
            Some("Manager is checking")
        );
        assert!(!app.specification_chat_busy());
        assert!(app.specification_chat_progress().is_none());
        assert!(app.manager_running());
        assert!(app.manager_progress().is_some());
    }

    /// Production-boundary test: a disposable Git repository verifies that the
    /// user action reloads the designated published ref and that invalid
    /// repository content leaves the previously loaded state intact. A mocked
    /// state loader would not prove the Git pin boundary. No network, Docker,
    /// SSH, or credentials are used; setup cost is low.
    #[test]
    fn published_spec_refresh_reloads_and_fails_closed() {
        let mut app = crate::app::root::board_tests::fixture();
        let Screen::Connected(project) = &mut app.screen else {
            unreachable!();
        };
        let root = project.state.repo_root.clone();
        let original_pin = project.state.published_spec_pin.clone().unwrap();
        publish_feature(&root, "F1", "A published fixture feature");
        git(&root, &["add", "docs/koolade/features"]);
        git(
            &root,
            &[
                "-c",
                "user.name=Koolade Test",
                "-c",
                "user.email=koolade@example.test",
                "commit",
                "-m",
                "Publish fixture feature",
            ],
        );

        app.apply_header_action(HeaderAction::RefreshPublishedSpec);

        let Screen::Connected(project) = &mut app.screen else {
            unreachable!();
        };
        let refreshed_pin = project.state.published_spec_pin.as_ref().unwrap();
        assert_ne!(refreshed_pin.commit_sha, original_pin.commit_sha);
        assert!(
            project
                .state
                .active_features
                .iter()
                .any(|(id, _)| id == "F1")
        );
        assert_eq!(
            app.toasts.last_message(),
            Some("Published specification refreshed")
        );

        let loaded_pin = project.state.published_spec_pin.clone();
        let loaded_features = project.state.active_features.clone();
        publish_feature(&root, "F1", "A second feature with a conflicting ID");
        git(&root, &["add", "docs/koolade/features"]);
        git(
            &root,
            &[
                "-c",
                "user.name=Koolade Test",
                "-c",
                "user.email=koolade@example.test",
                "commit",
                "-m",
                "Publish duplicate fixture ID",
            ],
        );

        app.apply_header_action(HeaderAction::RefreshPublishedSpec);

        let Screen::Connected(project) = &app.screen else {
            unreachable!();
        };
        assert_eq!(project.state.published_spec_pin, loaded_pin);
        assert_eq!(project.state.active_features, loaded_features);
        assert!(
            app.toasts.last_message().is_some_and(
                |message| message.contains("published feature display ID is duplicated")
            )
        );
    }

    fn publish_feature(root: &Path, display_id: &str, title: &str) {
        let source = format!(
            "# {display_id}: {title}\n\n## Intent\n\nSynthetic fixture.\n\n## Current Behavior\n\nNot yet available.\n\n## Desired Behavior\n\nThe feature is available.\n\n## Scope\n\nFixture only.\n\n## Affected Product Areas\n\nTest fixture.\n\n## Requirements\n\n- REQ-001: The fixture feature is published.\n\n## Decisions and Assumptions\n\nNone.\n\n## Acceptance Criteria\n\n1. The published feature is readable.\n"
        );
        let identified =
            crate::domain::ArtifactIdentity::preserve_markdown(&source, None, display_id, title)
                .unwrap();
        let identity = crate::domain::ArtifactIdentity::from_markdown(&identified)
            .unwrap()
            .unwrap();
        let markdown = crate::domain::ChangeMetadata::write_markdown(
            &identified,
            &identity,
            crate::domain::ChangeStatus::Ready,
        )
        .unwrap();
        let path = format!("docs/koolade/features/{}.md", identity.uid);
        let file = root.join(path);
        std::fs::write(&file, markdown).unwrap();
    }

    fn git(root: &Path, args: &[&str]) {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
