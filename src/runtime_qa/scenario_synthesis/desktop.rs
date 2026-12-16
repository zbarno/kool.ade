use crate::runtime_qa::{QaDriverActionV1 as Action, QaScenarioStepV1, QaScenarioV1};

pub(super) const INSTRUCTIONS: &str = "TRUSTED LINUX DESKTOP ASSERTION GUIDANCE: use expected_state only for a grounded literal value returned by that exact action. Any step with non-null expected_state must have screenshot_checkpoint true. For real functional assertions, pair a literal expected_state with a checkpoint; use only values grounded in the approved request or evidence. Do not put visual semantics, inferred UI meaning, or sentences describing the UI in expected_state. Put semantic expectations in expected_results and visual_expectations with screenshot checkpoints. Never claim coverage that was not tested and never invent titles, labels, coordinates, IDs, or other values. Leave scenarios empty when no valid scenarios can be drafted; invalid drafts are rejected. On the Linux X11 driver, expected_state is an optional case-insensitive literal substring of the action's returned state. Use null for launch. WaitForWindow and ListWindows return window IDs, titles and geometry. For WaitForWindow use null to wait for any owned window, or a known literal title from evidence. A visible control label or a sentence describing the UI cannot be inferred from window metadata. After an asynchronous UI change, wait_for_paint takes window_id and milliseconds (1 through 10000), with null expected_state and screenshot_checkpoint true. Choose an interval within the scenario deadline and inspect the resulting image for the expected control. TypeText returns a character count and KeyChord returns a key count. A checkpoint captures evidence; it does not branch or stop the action sequence. Use only evidenced coordinates and focus targets. The active window selector requires exactly one visible owned window. TypeText supports ASCII letters, digits, space, newline and tab. Use supported key chords for punctuation. Use Ctrl or Control for the control key. For mixed visual and nonvisual criteria, draft a scenario only when the actual visual slice is grounded in the evidenced application and exercised through desktop actions with screenshot review. State separately which specific nonvisual parts need independent corroboration by supplied validated passing functional test evidence. Test names and provenance hashes alone do not prove behavior, requirement coverage, or visual state. Never fabricate a visual observation or let test evidence replace required visual execution or review.";

pub(super) fn require_expected_state_checkpoints(
    scenarios: &mut [QaScenarioV1],
    max_screenshots: u16,
) -> Result<(), String> {
    for scenario in scenarios.iter_mut() {
        for step in &mut scenario.steps {
            if step.expected_state.is_some() {
                step.screenshot_checkpoint = true;
            }
        }
    }
    let screenshot_count = scenarios
        .iter()
        .flat_map(|scenario| &scenario.steps)
        .filter(|step| step.screenshot_checkpoint)
        .count();
    if screenshot_count > usize::from(max_screenshots) {
        return Err(format!(
            "Desktop QA draft requests {screenshot_count} screenshot checkpoints, exceeding the limit of {max_screenshots}."
        ));
    }
    Ok(())
}

pub(super) fn validate(scenarios: &[QaScenarioV1]) -> Result<(), String> {
    for scenario in scenarios {
        for (index, step) in scenario.steps.iter().enumerate() {
            validate_step(step).map_err(|error| {
                format!(
                    "Desktop QA scenario {} step {}: {error}",
                    scenario.id,
                    index + 1
                )
            })?;
        }
    }
    Ok(())
}

fn validate_step(step: &QaScenarioStepV1) -> Result<(), &'static str> {
    let observed = match &step.driver_action {
        Action::LaunchValidatedTarget if step.expected_state.is_some() => {
            return Err("launch has no post-launch window observation; use WaitForWindow");
        }
        Action::TypeText { text } => {
            for ch in text.chars() {
                crate::runtime_qa::desktop_keyboard::character(ch)?;
            }
            format!("typed {} characters", text.chars().count())
        }
        Action::KeyChord { keys } => {
            for key in keys {
                crate::runtime_qa::desktop_keyboard::key(key)?;
            }
            format!("sent {}-key chord", keys.len())
        }
        Action::ReadAppLogs => "application logs requested".into(),
        _ => return Ok(()),
    };
    if step
        .expected_state
        .as_ref()
        .is_some_and(|expected| !observed.contains(&expected.to_lowercase()))
    {
        return Err(
            "expected_state cannot match the action result; put visual expectations in screenshot review",
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_draft_rejects_unobservable_launch_and_unsupported_input() {
        let step = |driver_action, expected: Option<&str>| QaScenarioStepV1 {
            driver_action,
            expected_state: expected.map(str::to_owned),
            screenshot_checkpoint: true,
        };
        assert!(
            validate_step(&step(
                Action::LaunchValidatedTarget,
                Some("Welcome is visible")
            ))
            .is_err()
        );
        assert!(validate_step(&step(Action::LaunchValidatedTarget, None)).is_ok());
        assert!(
            validate_step(&step(
                Action::TypeText {
                    text: "/fixture".into()
                },
                None
            ))
            .is_err()
        );
        assert!(
            validate_step(&step(
                Action::KeyChord {
                    keys: vec!["Control_L".into()]
                },
                None
            ))
            .is_err()
        );
        let chord = Action::KeyChord {
            keys: vec!["Ctrl".into(), "l".into()],
        };
        assert!(validate_step(&step(chord.clone(), Some("location field has focus"))).is_err());
        assert!(validate_step(&step(chord, Some("2-key chord"))).is_ok());
    }

    fn scenario(steps: Vec<QaScenarioStepV1>) -> QaScenarioV1 {
        QaScenarioV1 {
            schema_version: 1,
            id: "00000000-0000-4000-8000-000000000001".into(),
            requirement_ids: vec!["REQ-1".into()],
            preconditions: vec![],
            steps,
            expected_results: vec!["Observed result".into()],
            negative_paths: vec![],
            visual_expectations: vec![],
            redaction_regions: vec![],
            priority: 1,
        }
    }

    #[test]
    fn grounded_wait_for_window_assertion_gets_checkpoint_and_other_steps_stay_unchanged() {
        let mut scenarios = vec![scenario(vec![
            QaScenarioStepV1 {
                driver_action: Action::WaitForWindow,
                expected_state: Some("Preferences".into()),
                screenshot_checkpoint: false,
            },
            QaScenarioStepV1 {
                driver_action: Action::ListWindows,
                expected_state: None,
                screenshot_checkpoint: false,
            },
        ])];

        require_expected_state_checkpoints(&mut scenarios, 1).unwrap();

        assert!(scenarios[0].steps[0].screenshot_checkpoint);
        assert_eq!(
            scenarios[0].steps[0].expected_state.as_deref(),
            Some("Preferences")
        );
        assert!(!scenarios[0].steps[1].screenshot_checkpoint);
    }

    #[test]
    fn expected_state_checkpoint_normalization_rejects_over_bound_drafts() {
        let mut scenarios = vec![scenario(vec![
            QaScenarioStepV1 {
                driver_action: Action::ListWindows,
                expected_state: Some("window-1".into()),
                screenshot_checkpoint: false,
            },
            QaScenarioStepV1 {
                driver_action: Action::ListWindows,
                expected_state: None,
                screenshot_checkpoint: true,
            },
        ])];

        let error = require_expected_state_checkpoints(&mut scenarios, 1).unwrap_err();
        assert!(error.contains("exceeding the limit of 1"));
    }
}
