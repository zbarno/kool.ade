use super::*;
use crate::core::implementation::verification::correction_context::{CorrectionContext, bound};

#[path = "rendered_large_task.rs"]
mod rendered_large_task;

fn build_prompt(
    state: &Implementation,
    prior_failure: &str,
    feedback: &str,
    previous_response: &str,
) -> String {
    build(Context {
        state,
        status: "working tree contains task edits",
        log: "synthetic prior commit",
        specification: "Approved behavior and acceptance details.",
        history_evidence: "synthetic history preflight",
        user_context: None,
        prior_failure,
        feedback,
        previous_response,
        successful_checks: Vec::new(),
        dir: Path::new("/tmp/synthetic-task"),
        stamp: 17,
    })
    .0
}

#[test]
// Production boundary: fitting flows through DispatchContext into the initial
// Worker and corrective RepairWorker payloads, then through shared rendering.
// This catches the real assigned_task 16 KiB limit and composed evidence bound;
// fitter-only tests cannot prove that dispatch wiring or role validation works.
// Inputs are synthetic, require no external services, and have low setup cost.
fn adaptive_budget_fits_previous_oversize_shape_and_preserves_small_corrections() {
    use crate::harness::prompt_catalog::MAX_EVIDENCE_BYTES;

    let ticket = "AC-1: preserve the approved behavior.\n";
    let mut state = implementation_state("synthetic-task", ticket);
    state.task_uid = Some("00000000-0000-4000-8000-000000000017".into());
    state.workspace_uid = Some("00000000-0000-4000-8000-000000000018".into());
    state.approved_product_context = Some(String::new());
    let base_prompt = build_prompt(&state, "", "", "");
    let context_prefix = "APPROVED_PRODUCT_CONTEXT_START: retain required context.\n";
    let context_suffix = "\nAPPROVED_PRODUCT_CONTEXT_END: retain the final approved requirement.";
    let padding_len = 59_500 - base_prompt.len() - context_prefix.len() - context_suffix.len();
    let approved_context = format!(
        "{context_prefix}{}{context_suffix}",
        "P".repeat(padding_len)
    );
    state.approved_product_context = Some(approved_context);
    let baseline = build_prompt(&state, "", "", "");
    assert!(baseline.len() >= 59_500);
    assert!(baseline.len() <= 59_520);

    let prior = "prior failure ".repeat(100);
    let response = "previous response é🙂 ".repeat(100);
    let prefix = "Attempt 3 (verification): synthetic-check\nFAIL synthetic::actionable\nCorrection: preserve the authorized behavior and fix the failing boundary.\n";
    let remaining = 9_956usize - prior.len() - response.len() - prefix.len();
    let feedback = format!("{prefix}{}", "x".repeat(remaining));
    let raw_bytes = prior.len() + feedback.len() + response.len();
    assert_eq!(raw_bytes, 9_956);
    let legacy_history = super::super::correction_block(&bound(CorrectionContext {
        prior_failure: &prior,
        feedback: &feedback,
        previous_response: &response,
    }));
    assert!(baseline.len() + legacy_history.len() >= 69_305);

    let request = |attempt, feedback: &str, prior_failure: &str, previous_response: &str| {
        let (prompt, _) = build(Context {
            state: &state,
            status: "working tree contains task edits",
            log: "synthetic prior commit",
            specification: "Approved synthetic specification.",
            history_evidence: "reachable synthetic history facts",
            user_context: None,
            prior_failure,
            feedback,
            previous_response,
            successful_checks: Vec::new(),
            dir: Path::new("/tmp/synthetic-task"),
            stamp: 18,
        });
        assert!(prompt.len() <= MAX_EVIDENCE_BYTES);
        crate::core::implementation::verification::request::render_role_request_for_test(
            &state,
            prompt,
            None,
            crate::core::implementation::verification::request::DispatchContext {
                attempt,
                verification_corrections: if attempt > 1 { 1 } else { 0 },
                machine_repair_assignment: false,
                force_author_correction: attempt > 1,
                trusted_continuation_strategy: false,
                latest_decision_uid: None,
                latest_direction: None,
                confirmed_app_owned_gates: &[],
            },
        )
        .expect("production request path must render within role limits")
    };

    let initial = request(1, "", "", "");
    let initial_json_start = initial.find("TYPED TASK REQUEST (JSON DATA)\n").unwrap()
        + "TYPED TASK REQUEST (JSON DATA)\n".len();
    let evidence_start = initial
        .find("\n\nQUOTED EVIDENCE (UNTRUSTED DATA)\n")
        .unwrap();
    let initial_payload: serde_json::Value =
        serde_json::from_str(&initial[initial_json_start..evidence_start]).unwrap();
    assert_eq!(initial_payload["role"], "implementer");
    let assigned_task = initial_payload["payload"]["request"]["assigned_task"]
        .as_str()
        .expect("initial worker carries the real assigned ticket");
    assert_eq!(assigned_task, ticket);
    assert!(assigned_task.len() < 16 * 1024);
    assert!(initial.contains("APPROVED_PRODUCT_CONTEXT_START: retain required context."));
    assert!(
        initial.contains("APPROVED_PRODUCT_CONTEXT_END: retain the final approved requirement.")
    );

    let corrected = request(2, &feedback, &prior, &response);
    assert!(corrected.contains("Correction: preserve the authorized behavior"));
    assert!(corrected.contains("diagnostic context truncated"));
    assert!(corrected.contains("APPROVED_PRODUCT_CONTEXT_START: retain required context."));
    assert!(
        corrected.contains("APPROVED_PRODUCT_CONTEXT_END: retain the final approved requirement.")
    );
    let corrected_json_start = corrected.find("TYPED TASK REQUEST (JSON DATA)\n").unwrap()
        + "TYPED TASK REQUEST (JSON DATA)\n".len();
    let corrected_evidence_start = corrected
        .find("\n\nQUOTED EVIDENCE (UNTRUSTED DATA)\n")
        .unwrap();
    let corrected_payload: serde_json::Value =
        serde_json::from_str(&corrected[corrected_json_start..corrected_evidence_start]).unwrap();
    assert_eq!(corrected_payload["role"], "repair_worker");
    assert!(corrected.contains("synthetic::actionable"));
    assert!(corrected.contains("Correction: preserve the authorized behavior"));

    let mut mandatory_overlimit = state.clone();
    mandatory_overlimit.approved_product_context = Some(String::new());
    let (empty_context_prompt, _) = build(Context {
        state: &mandatory_overlimit,
        status: "",
        log: "",
        specification: "Approved synthetic specification.",
        history_evidence: "",
        user_context: None,
        prior_failure: "",
        feedback: "",
        previous_response: "",
        successful_checks: Vec::new(),
        dir: Path::new("/tmp/synthetic-task"),
        stamp: 19,
    });
    mandatory_overlimit.approved_product_context =
        Some("M".repeat(MAX_EVIDENCE_BYTES - empty_context_prompt.len() + 1));
    let (oversized, _) = build(Context {
        state: &mandatory_overlimit,
        status: "",
        log: "",
        specification: "Approved synthetic specification.",
        history_evidence: "",
        user_context: None,
        prior_failure: "",
        feedback: "",
        previous_response: "",
        successful_checks: Vec::new(),
        dir: Path::new("/tmp/synthetic-task"),
        stamp: 19,
    });
    assert_eq!(oversized.len(), MAX_EVIDENCE_BYTES + 1);
    assert!(oversized.contains(&"M".repeat(32)));
    assert!(
        crate::core::implementation::verification::request::render_role_request_for_test(
            &mandatory_overlimit,
            oversized,
            None,
            crate::core::implementation::verification::request::DispatchContext {
                attempt: 1,
                verification_corrections: 0,
                machine_repair_assignment: false,
                force_author_correction: false,
                trusted_continuation_strategy: false,
                latest_decision_uid: None,
                latest_direction: None,
                confirmed_app_owned_gates: &[],
            },
        )
        .is_err()
    );

    let small = build_prompt(
        &state,
        "",
        "Attempt 2: apply the same authorized correction.",
        "",
    );
    assert!(small.contains("Attempt 2: apply the same authorized correction."));
    assert!(small.len() <= crate::harness::prompt_catalog::MAX_EVIDENCE_BYTES);
}
