use serde::{Deserialize, Serialize};
#[cfg(test)]
mod tests;

/// Application-owned scope for one Manager-assigned code-review or Runtime QA repair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ManagerRepairContextV1 {
    pub work_id: String,
    pub task_uid: String,
    pub finding_id: String,
    #[serde(default)]
    pub finding_fingerprint: Option<String>,
    pub reviewed_subject_hash: String,
    pub reviewed_head_sha: String,
    pub evidence_ref: String,
    pub manager_reason: String,
    pub finding_record: String,
    /// Exact validated code-review receipt for new assignments; absent on legacy/QA state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_receipt_binding: Option<String>,
    /// Additional independently tracked findings assigned in this same-revision repair.
    /// Missing on older persisted contexts and on Runtime QA assignments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code_review_findings: Vec<ManagerCodeReviewRepairFindingV1>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ManagerCodeReviewRepairFindingV1 {
    pub work_id: String,
    pub finding_id: String,
    pub finding_fingerprint: String,
    pub evidence_ref: String,
    pub manager_reason: String,
    pub finding_record: String,
}

impl ManagerRepairContextV1 {
    pub(crate) fn is_runtime_qa(&self) -> bool {
        self.evidence_ref.starts_with("runtime-qa-finding:")
    }

    pub(crate) fn validate(&self) -> anyhow::Result<()> {
        let evidence_ref_valid = if self.is_runtime_qa() {
            let finding = self
                .evidence_ref
                .strip_prefix("runtime-qa-finding:")
                .unwrap_or_default();
            uuid::Uuid::parse_str(finding).is_ok()
                && uuid::Uuid::parse_str(finding)
                    .is_ok_and(|id| id.hyphenated().to_string() == finding)
        } else {
            self.evidence_ref.starts_with("code-review-finding:")
                && self.evidence_ref.len() == 44
                && self.evidence_ref[20..]
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit())
        };
        anyhow::ensure!(
            uuid::Uuid::parse_str(&self.work_id).is_ok()
                && uuid::Uuid::parse_str(&self.task_uid).is_ok()
                && !self.finding_id.trim().is_empty()
                && self.finding_id.len() <= 128
                && self.finding_fingerprint.as_deref().is_none_or(is_sha256)
                && is_sha256(&self.reviewed_subject_hash)
                && is_git_oid(&self.reviewed_head_sha)
                && self
                    .reviewed_receipt_binding
                    .as_deref()
                    .is_none_or(is_sha256)
                && (!self.is_runtime_qa() || self.reviewed_receipt_binding.is_none())
                && evidence_ref_valid
                && self.manager_reason.trim().len() >= 16
                && self.manager_reason.len() <= 2048
                && !self.finding_record.trim().is_empty()
                && self.finding_record.len() <= 8192,
            "Manager repair context is invalid or exceeds its limits"
        );
        anyhow::ensure!(
            self.code_review_findings.len() <= 64
                && (self.code_review_findings.is_empty()
                    || self.reviewed_receipt_binding.is_some())
                && (!self.is_runtime_qa() || self.code_review_findings.is_empty())
                && self.code_review_findings.iter().all(|finding| {
                    uuid::Uuid::parse_str(&finding.work_id).is_ok()
                        && !finding.finding_id.trim().is_empty()
                        && finding.finding_id.len() <= 128
                        && is_sha256(&finding.finding_fingerprint)
                        && finding.evidence_ref.starts_with("code-review-finding:")
                        && finding.evidence_ref.len() == 44
                        && finding.evidence_ref[20..]
                            .bytes()
                            .all(|byte| byte.is_ascii_hexdigit())
                        && finding.manager_reason.trim().len() >= 16
                        && finding.manager_reason.len() <= 2048
                        && !finding.finding_record.trim().is_empty()
                        && finding.finding_record.len() <= 8192
                }),
            "Manager code-review repair findings are invalid or exceed their limits"
        );
        let mut work_ids = std::collections::HashSet::new();
        let mut finding_ids = std::collections::HashSet::new();
        let mut fingerprints = std::collections::HashSet::new();
        let mut evidence_refs = std::collections::HashSet::new();
        work_ids.insert(self.work_id.as_str());
        finding_ids.insert(self.finding_id.as_str());
        evidence_refs.insert(self.evidence_ref.as_str());
        if let Some(fingerprint) = self.finding_fingerprint.as_deref() {
            fingerprints.insert(fingerprint);
        }
        for finding in &self.code_review_findings {
            anyhow::ensure!(
                work_ids.insert(finding.work_id.as_str())
                    && finding_ids.insert(finding.finding_id.as_str())
                    && fingerprints.insert(finding.finding_fingerprint.as_str())
                    && evidence_refs.insert(finding.evidence_ref.as_str()),
                "Manager repair batch contains duplicate identities"
            );
        }
        if !self.is_runtime_qa() {
            let mut evidence_bytes = 0usize;
            for (finding_id, evidence_ref, manager_reason, finding_record) in std::iter::once((
                &self.finding_id,
                &self.evidence_ref,
                &self.manager_reason,
                &self.finding_record,
            ))
            .chain(self.code_review_findings.iter().map(|finding| {
                (
                    &finding.finding_id,
                    &finding.evidence_ref,
                    &finding.manager_reason,
                    &finding.finding_record,
                )
            })) {
                let content = serde_json::to_string(&serde_json::json!({
                    "findingId": finding_id,
                    "evidenceRef": evidence_ref,
                    "managerReason": manager_reason,
                    "findingRecord": finding_record,
                }))?;
                evidence_bytes += serde_json::to_string(&content)?.len() + 512;
            }
            anyhow::ensure!(
                evidence_bytes <= 60 * 1024,
                "Manager repair evidence exceeds the safe rendered payload budget"
            );
        }
        Ok(())
    }
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn is_git_oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}
