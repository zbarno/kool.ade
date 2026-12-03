use crate::runtime_qa::{QaDriverActionV1 as Action, QaScenarioStepV1, QaScenarioV1};

pub(super) const INSTRUCTIONS: &str = "On the Linux X11 driver, expected_state is an optional case-insensitive literal substring of the action's returned state. Use null for launch. WaitForWindow and ListWindows return window IDs, titles and geometry. For WaitForWindow use null to wait for any owned window, or a known literal title from evidence. A visible control label or a sentence describing the UI cannot be inferred from window metadata. After an asynchronous UI change, wait_for_paint takes window_id and milliseconds (1 through 10000), with null expected_state and screenshot_checkpoint true. Choose an interval within the scenario deadline and inspect the resulting image for the expected control. TypeText returns a character count and KeyChord returns a key count. Put semantic expectations in expected_results and visual_expectations with screenshot checkpoints. A checkpoint captures evidence; it does not branch or stop the action sequence. Use only evidenced coordinates and focus targets. The active window selector requires exactly one visible owned window. TypeText supports ASCII letters, digits, space, newline and tab. Use supported key chords for punctuation. Use Ctrl or Control for the control key.";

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
}
