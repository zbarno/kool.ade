use super::remember_clarification_result;
use crate::domain::chatlog::{ChatMessage, ChatRole};

#[test]
// Production boundary: a readiness result must appear in the feature's durable
// task conversation, where the assessment was requested. The planner persistence
// test alone cannot prove the app routes its completion to the visible task thread.
// Dependencies: temporary local app state only; no services. Setup cost: low.
fn readiness_result_is_saved_to_its_feature_task_conversation() {
    let _environment = crate::test_support::lock_process_environment();
    let mut app = crate::app::root::board_tests::fixture();
    let crate::app::root::Screen::Connected(project) = &mut app.screen else {
        panic!("fixture must be connected");
    };
    let markdown = crate::domain::ArtifactIdentity::preserve_markdown(
        "# F1: Readiness fixture\n\n**Status:** Ready\n",
        None,
        "F1",
        "Readiness fixture",
    )
    .unwrap();
    let feature_uid = crate::domain::ArtifactIdentity::from_markdown(&markdown)
        .unwrap()
        .unwrap()
        .uid;
    project.state.active_features.push(("F1".into(), markdown));
    let message = ChatMessage::new(ChatRole::System, "Readiness assessment saved.", None);

    remember_clarification_result(project, Some(&feature_uid), message);

    assert_eq!(
        project.task_chats.messages["feature:F1"]
            .last()
            .unwrap()
            .text,
        "Readiness assessment saved."
    );
    assert!(
        !project
            .chat
            .iter()
            .any(|entry| { entry.text == "Readiness assessment saved." })
    );
}
