use super::*;
#[path = "failed_guidance/recovered_implementation.rs"]
mod recovered_implementation;

// Production Task Details projection and painter boundary: this covers the
// saved recovery disposition, lifecycle/attention projection, optional typed
// guidance, and the still-available normal resume action together. A unit
// eligibility check cannot prove those read models compose in the real modal.
// Local Git fixture only; no provider or Docker. Setup is one fixture and a
// handful of headless frames.
#[test]
fn blocked_failed_implementation_offers_collapsible_guidance_and_normal_resume() {
    let mut app = fixture();
    let key = "planning/tasks/fixture/001-task.md";
    if let Screen::Connected(project) = &mut app.screen {
        project.queue.auto_build = false;
        let mut record = project
            .implementation_states
            .values()
            .next()
            .expect("fixture implementation exists")
            .clone();
        record.ticket = key.into();
        record.ticket_text = "# First task".into();
        record.status = crate::core::implementation::ImplementationStatus::Blocked;
        record.detail = "Verification stopped after the selected CLI proof expired.".into();
        record.pr_url = None;
        record.pr_state = None;
        record.pr_details = None;
        record.pr_checked_at = None;
        record.pr_check_attempted_at = None;
        record.pr_check_error = None;
        record.verified_head = None;
        record.merged_commit = None;
        let failure_detail = record.detail.clone();
        project.implementation_states.insert(key.into(), record);
        project.queue.blocked.insert(
            key.into(),
            crate::core::implementation::Failure::new(
                crate::core::implementation::FailureKind::ProviderCapabilityMismatch,
                crate::core::implementation::RecoveryDisposition::AwaitCapabilityRefresh,
                failure_detail,
            ),
        );
    }

    let view = crate::ui::Surface::task_detail_view(&mut app, key).expect("task detail view");
    assert_eq!(
        view.failure_disposition,
        Some(crate::core::implementation::RecoveryDisposition::AwaitCapabilityRefresh)
    );
    assert!(!view.auto_build);
    assert!(view.lifecycle_pr_status.is_none());
    assert!(!matches!(
        view.attention,
        Some(crate::core::attention::View::Ready(_))
    ));

    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let output = click_text(&mut app, &ctx, "First task");
    assert!(text_position(&output, "Add guidance before resuming").is_some());
    assert!(text_position(&output, "Resume implementation").is_some());
    assert!(text_position(&output, "Enter your answer…").is_none());

    let output = click_text(&mut app, &ctx, "Add guidance before resuming");
    assert!(text_position(&output, "Add implementation guidance before resuming…").is_some());
    assert!(text_position(&output, "Submit guidance & resume").is_some());
    assert!(text_position(&output, "Resume implementation").is_some());

    if let Screen::Connected(project) = &mut app.screen {
        project
            .queue
            .blocked
            .get_mut(key)
            .expect("saved blocker")
            .recovery = crate::core::implementation::RecoveryDisposition::ExplicitResume;
    }
    let view = crate::ui::Surface::task_detail_view(&mut app, key).expect("task detail view");
    assert_eq!(
        view.failure_disposition,
        Some(crate::core::implementation::RecoveryDisposition::ExplicitResume)
    );
    assert!(!view.auto_build);
    let output = frame(&mut app, &ctx, vec![]);
    assert!(text_position(&output, "Add guidance before resuming").is_some());
    assert!(text_position(&output, "Resume implementation").is_some());

    // A refreshed CLI proof can reclassify the same manual blocker as
    // UserAction. Guidance remains available while there is no saved decision.
    if let Screen::Connected(project) = &mut app.screen {
        project
            .queue
            .blocked
            .get_mut(key)
            .expect("saved blocker")
            .recovery = crate::core::implementation::RecoveryDisposition::UserAction;
    }
    let view = crate::ui::Surface::task_detail_view(&mut app, key).expect("task detail view");
    assert_eq!(
        view.failure_disposition,
        Some(crate::core::implementation::RecoveryDisposition::UserAction)
    );
    assert!(!view.conversation_active);
    let output = frame(&mut app, &ctx, vec![]);
    assert!(text_position(&output, "Add guidance before resuming").is_some());

    // Approval state takes precedence over the guidance disclosure.
    if let Screen::Connected(project) = &mut app.screen {
        let record = project
            .implementation_states
            .get_mut(key)
            .expect("rebound implementation");
        record.status = crate::core::implementation::ImplementationStatus::AwaitingApproval;
        record.pr_url = None;
    }
    let output = frame(&mut app, &ctx, vec![]);
    assert!(text_position(&output, "Add guidance before resuming").is_none());
    assert!(text_position(&output, "Approve and create pull request").is_some());

    // Cancellation also suppresses all resume guidance in the production view.
    if let Screen::Connected(project) = &mut app.screen {
        let document = project
            .task_documents
            .iter()
            .find(|document| document.path == key)
            .expect("first task document");
        project
            .cancelled_work
            .insert(crate::persistence::cancelled_work::task_id(document));
    }
    let output = frame(&mut app, &ctx, vec![]);
    assert!(text_position(&output, "Add guidance before resuming").is_none());
    assert!(text_position(&output, "Cancelled").is_some());
}

#[test]
fn ready_implementation_keeps_the_guidance_disclosure_hidden() {
    let mut app = fixture();
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let output = click_text(&mut app, &ctx, "First task");
    assert!(text_position(&output, "Add guidance before resuming").is_none());
}

// Production Task Details painter with a ready failure explanation: verifies
// the existing typed response is the only form, then verifies a current saved
// decision suppresses further guidance. Local Git fixture; no provider or
// Docker. Setup is one fixture and a few headless frames.
#[test]
fn ready_brief_uses_one_existing_answer_route_and_hides_guidance_for_saved_decisions() {
    let mut app = fixture();
    let key = "planning/tasks/fixture/001-task.md";
    if let Screen::Connected(project) = &mut app.screen {
        project.queue.auto_build = false;
        let mut record = project
            .implementation_states
            .values()
            .next()
            .expect("fixture implementation exists")
            .clone();
        record.ticket = key.into();
        record.ticket_text = "# First task".into();
        record.status = crate::core::implementation::ImplementationStatus::Blocked;
        record.detail = "Verification stopped after the selected CLI proof expired.".into();
        record.pr_url = None;
        record.pr_state = None;
        record.pr_details = None;
        record.pr_checked_at = None;
        record.pr_check_attempted_at = None;
        record.pr_check_error = None;
        record.verified_head = None;
        record.merged_commit = None;
        project
            .implementation_states
            .insert(key.into(), record.clone());
        project.queue.blocked.insert(
            key.into(),
            crate::core::implementation::Failure::new(
                crate::core::implementation::FailureKind::ProviderCapabilityMismatch,
                crate::core::implementation::RecoveryDisposition::AwaitCapabilityRefresh,
                record.detail,
            ),
        );
    }
    app.attention_fixture.insert(
        key.into(),
        crate::core::attention::Brief {
            problem: "Verification needs an operator direction.".into(),
            recommendation: None,
            options: vec![],
            steps: vec![crate::core::attention::HumanStep {
                owner: "Operator".into(),
                action: "Provide implementation guidance before resuming.".into(),
            }],
            after: "Resume after providing guidance.".into(),
        },
    );

    let view = crate::ui::Surface::task_detail_view(&mut app, key).expect("task detail view");
    assert!(!view.messages.iter().any(|message| {
        message.role == crate::domain::ChatRole::User
            && !message.text.trim().is_empty()
            && message.answer_context.as_deref() == view.answer_context.as_deref()
    }));
    assert!(matches!(
        view.attention,
        Some(crate::core::attention::View::Ready(ref brief))
            if brief.options.is_empty() && !brief.steps.is_empty()
    ));

    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let output = click_text(&mut app, &ctx, "First task");
    assert!(text_position(&output, "Add guidance before resuming").is_none());
    assert_eq!(visible_text_count(&output, "Submit answer"), 1);
    assert_eq!(visible_text_count(&output, "Your response"), 1);
    assert!(text_position(&output, "Enter your answer…").is_some());
    assert!(text_position(&output, "Resume implementation").is_some());

    let view = crate::ui::Surface::task_detail_view(&mut app, key).expect("task detail view");
    let answer_context = view.answer_context.expect("saved failure context");
    if let Screen::Connected(project) = &mut app.screen {
        let mut answer = crate::domain::ChatMessage::new(
            crate::domain::ChatRole::User,
            "My answer: Keep the current implementation direction.",
            Some(key.into()),
        );
        answer.answer_context = Some(answer_context);
        project.task_chats.messages.insert(key.into(), vec![answer]);
    }
    let output = frame(&mut app, &ctx, vec![]);
    assert!(text_position(&output, "Add guidance before resuming").is_none());
    assert_eq!(visible_text_count(&output, "Submit answer"), 0);
    assert!(text_position(&output, "Resume implementation").is_some());
}

fn visible_text_count(output: &egui::FullOutput, label: &str) -> usize {
    output
        .shapes
        .iter()
        .filter(|shape| {
            matches!(
                &shape.shape,
                egui::Shape::Text(text) if text.galley.text() == label
            )
        })
        .count()
}
