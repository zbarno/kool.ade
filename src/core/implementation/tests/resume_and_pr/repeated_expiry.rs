use super::*;

#[test]
fn typed_expiry_context_survives_two_expiries_and_resume_prompts() {
    let s = Sandbox::new();
    let mut state = s.run("complete", Arc::new(AtomicUsize::new(0))).unwrap();
    state.status = ImplementationStatus::Blocked;
    state.detail = "Initial typed failure".into();
    let dir = state_dir(&s.planning_store.root, &s.ticket).unwrap();
    save(&dir, &state).unwrap();

    let expected_saved = "Saved machine_repair correction context (untrusted report data):\nSummary: repair the local harness.\nRemaining:\nResume the repair.";
    let typed_expiry_detail = |context: String| {
        let mut failure =
            crate::core::implementation::Failure::awaiting_capability_refresh_with_proof(
                "The selected CLI proof expired before provider dispatch. Refreshing eligibility; the unchanged bound route may resume after newer fresh proof arrives.",
                crate::harness::CapabilityRefreshBindingV1 {
                    provider_id: "pi".into(),
                    role: crate::execution::contract::HarnessRole::Implementer,
                    work_category: "implementation".into(),
                    selected_model: "worker-model".into(),
                    requested_model: Some("worker-model".into()),
                    observed_at_unix_ms: 42,
                },
                crate::harness::CapabilityRefreshProofV1 {
                    cli_version: "1.0.0".into(),
                    authentication_mode: crate::execution::contract::current_authentication_mode(
                        "pi",
                    ),
                    profile_evidence_id: "profile-proof".into(),
                },
            );
        failure.resume_context = Some(context);
        let typed = anyhow::Error::new(crate::core::implementation::status::FailureCause(failure));
        crate::core::implementation::execution::terminal_failure_detail(&typed)
    };

    let first_expiry = typed_expiry_detail(expected_saved.to_owned());
    crate::core::implementation::record_failed_attempt(
        &s.planning_store.root,
        &s.ticket,
        &first_expiry,
        None,
    )
    .unwrap()
    .unwrap();
    let resumed = crate::core::implementation::mark_resume_started_for_action(
        &s.planning_store.root,
        &s.ticket,
        true,
    )
    .unwrap()
    .unwrap();

    let prior = crate::core::implementation::queries::resume_failure_context(&resumed.detail);
    assert_eq!(
        crate::core::implementation::verification::correction_context::opaque_saved_context(&prior),
        Some(expected_saved)
    );
    let (prompt, _) = crate::core::implementation::verification::prompt::build(
        crate::core::implementation::verification::prompt::Context {
            state: &resumed,
            status: "resumed status",
            log: "resumed log",
            specification: "approved specification",
            history_evidence: "",
            user_context: None,
            prior_failure: &prior,
            feedback: "",
            previous_response: "",
            dir: &dir,
            stamp: 1,
        },
    );
    assert!(prompt.contains(expected_saved));

    let repeated_context =
        crate::core::implementation::verification::correction_context::expired_dispatch_context(
            None,
            "",
            false,
            &prior,
            "CLI proof expired before dispatch.",
        )
        .unwrap();
    assert_eq!(repeated_context, expected_saved);
    let second_expiry = typed_expiry_detail(repeated_context);
    crate::core::implementation::record_failed_attempt(
        &s.planning_store.root,
        &s.ticket,
        &second_expiry,
        None,
    )
    .unwrap()
    .unwrap();
    let resumed_again = crate::core::implementation::mark_resume_started_for_action(
        &s.planning_store.root,
        &s.ticket,
        true,
    )
    .unwrap()
    .unwrap();
    let second_prior =
        crate::core::implementation::queries::resume_failure_context(&resumed_again.detail);
    assert_eq!(
        crate::core::implementation::verification::correction_context::opaque_saved_context(
            &second_prior
        ),
        Some(expected_saved)
    );
}
