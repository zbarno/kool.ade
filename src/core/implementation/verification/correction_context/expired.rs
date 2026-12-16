use super::labeled_verification_context;

#[cfg(test)]
pub(in crate::core::implementation) fn expired_dispatch_context(
    latest_correction: Option<(&'static str, &str)>,
    machine_repair: &str,
    keep_machine_repair: bool,
    prior_failure: &str,
    expiry_message: &str,
) -> Option<String> {
    expired_dispatch_context_with_strategy(
        latest_correction,
        None,
        machine_repair,
        keep_machine_repair,
        prior_failure,
        expiry_message,
    )
}

pub(in crate::core::implementation) fn expired_dispatch_context_with_strategy(
    latest_correction: Option<(&'static str, &str)>,
    repeat_strategy: Option<&str>,
    machine_repair: &str,
    keep_machine_repair: bool,
    prior_failure: &str,
    expiry_message: &str,
) -> Option<String> {
    let context_budget = 3_000usize.saturating_sub(expiry_message.chars().count() + 2);
    let strategy = repeat_strategy
        .filter(|strategy| !strategy.trim().is_empty())
        .map(|strategy| {
            let safe = crate::error::redact_secrets(strategy.trim());
            crate::core::context_build::clip(&safe, context_budget.min(700))
        })
        .unwrap_or_default();
    let latest = latest_correction
        .map(|(_, correction)| correction.trim())
        .unwrap_or_default();
    let machine_repair = if keep_machine_repair {
        machine_repair.trim()
    } else {
        ""
    };
    if latest.is_empty() && machine_repair.is_empty() {
        return if strategy.is_empty() {
            super::opaque_saved_context(prior_failure).map(|saved| {
                let safe = crate::error::redact_secrets(saved);
                crate::core::context_build::clip(&safe, context_budget)
            })
        } else {
            Some(format!(
                "Saved application no-progress strategy (trusted):\n{strategy}"
            ))
        };
    }
    let detail = if machine_repair.is_empty() {
        let phase = latest_correction.unwrap().0;
        let label = format!("Saved {phase} correction context (untrusted diagnostic):\n");
        let safe = crate::error::redact_secrets(latest);
        if phase == "verification" {
            labeled_verification_context(&label, &safe, context_budget)
        } else {
            let safe = crate::error::redact_secrets(&format!("{label}{latest}"));
            crate::core::context_build::clip(&safe, context_budget)
        }
    } else {
        let machine_labeled = format!(
            "Saved machine_repair correction context (untrusted report data):\n{machine_repair}"
        );
        let machine_safe = crate::error::redact_secrets(&machine_labeled);
        let machine = crate::core::context_build::clip(&machine_safe, context_budget.min(2_300));
        let report = if latest.is_empty() {
            String::new()
        } else {
            let report_labeled = format!(
                "\n\nSaved {} correction context (untrusted diagnostic):\n{latest}",
                latest_correction.unwrap().0
            );
            let report_safe = crate::error::redact_secrets(&report_labeled);
            let report_budget = context_budget
                .saturating_sub(machine.chars().count() + 2)
                .min(650);
            if report_budget > 20 {
                if latest_correction.is_some_and(|(phase, _)| phase == "verification") {
                    let label =
                        "\n\nSaved verification correction context (untrusted diagnostic):\n";
                    let safe = crate::error::redact_secrets(latest);
                    labeled_verification_context(label, &safe, report_budget)
                } else {
                    crate::core::context_build::clip(&report_safe, report_budget)
                }
            } else {
                String::new()
            }
        };
        format!("{machine}{report}")
    };
    if strategy.is_empty() {
        Some(detail)
    } else {
        let prefix = format!("Saved application no-progress strategy (trusted):\n{strategy}\n\n");
        let max_detail = context_budget.saturating_sub(prefix.chars().count());
        Some(format!(
            "{prefix}{}",
            crate::core::context_build::clip(&detail, max_detail)
        ))
    }
}
