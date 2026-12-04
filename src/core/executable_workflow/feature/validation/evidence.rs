use super::GateResult;

#[derive(serde::Deserialize, serde::Serialize)]
pub(super) struct Evidence {
    pub(super) operation: String,
    pub(super) subject: String,
    pub(super) head: String,
    pub(super) checks: Vec<GateResult>,
    pub(super) preparation_error: Option<String>,
}

impl Evidence {
    pub(super) fn verdict(&self) -> anyhow::Result<bool> {
        if let Some(reason) = &self.preparation_error {
            anyhow::bail!(
                "Validation could not run. Reconcile operation {} before retrying. {}",
                self.operation,
                reason
            );
        }
        anyhow::ensure!(
            !self.checks.is_empty(),
            "No project check results were recorded. Reconcile operation {} before retrying.",
            self.operation
        );
        for check in &self.checks {
            anyhow::ensure!(
                check.passed.is_some(),
                "Validation outcome is unknown for {}. Reconcile operation {} before retrying. {}",
                check.command,
                self.operation,
                check.detail
            );
        }
        Ok(self.checks.iter().all(|check| check.passed == Some(true)))
    }

    pub(super) fn recorded_verdict(&self, output: &str) -> anyhow::Result<bool> {
        let verdict = self.verdict();
        // Older journals recorded preparation errors and empty reports as failed checks.
        let legacy_failure = output == "failed_validation_ref"
            && (self.preparation_error.is_some() || self.checks.is_empty());
        anyhow::ensure!(
            legacy_failure
                || matches!(
                    (output, &verdict),
                    ("validated_work_ref", Ok(true))
                        | ("failed_validation_ref", Ok(false))
                        | ("unknown_validation_ref", Err(_))
                ),
            "recorded validation verdict differs from its evidence"
        );
        verdict
    }
}
