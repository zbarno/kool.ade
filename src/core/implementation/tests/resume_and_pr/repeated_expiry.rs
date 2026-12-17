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
            successful_checks: Vec::new(),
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

/// Production boundary: persist and resume a Blocked Implementation after typed capability expiry.
/// Invariant: the final prompt retains the first failing test and panic/assertion diagnostics.
/// A selector unit test cannot prove those details survive task-state persistence and resume
/// reconstruction. Dependencies: temporary planning-store filesystem and Sandbox harness; no
/// Docker or provider. Setup cost: moderate, matching the neighboring resume lifecycle test.
#[test]
fn long_verification_failure_survives_expiry_storage_and_actual_resume_prompt() {
    let s = Sandbox::new();
    let mut state = s.run("complete", Arc::new(AtomicUsize::new(0))).unwrap();
    state.status = ImplementationStatus::Blocked;
    let dir = state_dir(&s.planning_store.root, &s.ticket).unwrap();
    let mut output = String::from("Verification command failed: cargo nextest run --all-targets\n");
    output.push_str(&"PASS noisy::passing_test\n".repeat(1_000));
    output.push_str("FAIL [0.123s] crate::first_failing_test\nthread 'crate::first_failing_test' panicked at src/parser.rs:417:9:\nassertion `left == right` failed: expected parsed token\n");
    output.push_str(&"PASS noisy::passing_test\n".repeat(1_000));
    output.push_str("PASS noisy::client_panicked_broker_request\n");
    output.push_str("Summary: 2000 tests, 1999 passed, 1 failed\n");
    output.push_str(&"é🙂 late output ".repeat(500));
    let correction =
        format!("Verification command failed: cargo nextest run --all-targets\n{output}");
    let secret = "https://synthetic-user:synthetic-secret@example.test";
    let correction =
        format!("{correction}\nSaved report correction context (untrusted diagnostic): {secret}");
    let expiry_message = "CLI proof expired before provider dispatch.";
    let saved =
        crate::core::implementation::verification::correction_context::expired_dispatch_context(
            Some(("verification", &correction)),
            "",
            false,
            "",
            expiry_message,
        )
        .unwrap();
    assert!(saved.contains("crate::first_failing_test"));
    assert!(saved.contains("src/parser.rs:417:9"));
    assert!(saved.contains("expected parsed token"));
    assert!(saved.contains("1999 passed, 1 failed"));
    assert!(saved.contains("cargo nextest run --all-targets"));
    assert!(!saved.contains("synthetic-secret"));
    assert!(saved.chars().count() + expiry_message.chars().count() + 2 <= 3_000);

    let typed_expiry_detail = |context: String| {
        let mut failure =
            crate::core::implementation::Failure::awaiting_capability_refresh_with_proof(
                expiry_message,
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

    state.detail = typed_expiry_detail(saved.clone());
    save(&dir, &state).unwrap();
    crate::core::implementation::record_failed_attempt(
        &s.planning_store.root,
        &s.ticket,
        &state.detail,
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
    let build_prompt = |state: &Implementation, prior: &str, stamp| {
        crate::core::implementation::verification::prompt::build(
            crate::core::implementation::verification::prompt::Context {
                state,
                status: "resumed status",
                log: "resumed log",
                specification: "approved specification",
                history_evidence: "",
                user_context: None,
                prior_failure: prior,
                feedback: "",
                previous_response: "",
                successful_checks: Vec::new(),
                dir: &dir,
                stamp,
            },
        )
        .0
    };
    let prompt = build_prompt(&resumed, &prior, 1);
    for detail in [
        "crate::first_failing_test",
        "src/parser.rs:417:9",
        "expected parsed token",
    ] {
        assert!(prompt.contains(detail), "resumed prompt omitted {detail}");
    }
    assert!(!prompt.contains("synthetic-secret"));

    let repeated =
        crate::core::implementation::verification::correction_context::expired_dispatch_context(
            None,
            "",
            false,
            &prior,
            expiry_message,
        )
        .unwrap();
    assert_eq!(repeated, saved);
    let detail = typed_expiry_detail(repeated);
    crate::core::implementation::record_failed_attempt(
        &s.planning_store.root,
        &s.ticket,
        &detail,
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
    let prompt = build_prompt(&resumed_again, &second_prior, 2);
    assert!(prompt.contains("crate::first_failing_test"));
    assert!(prompt.contains("expected parsed token"));
    assert!(!prompt.contains("synthetic-secret"));
}
