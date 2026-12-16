use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::QaScenarioSourceEvidenceV1;

pub(super) const MAX_FUNCTIONAL_TEST_BYTES: usize = 24 * 1024;
const MAX_RECEIPT_HASHES: usize = 128;
const MAX_TEST_LIST_BYTES: usize = 12 * 1024;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QaFunctionalScenarioEvidenceV1 {
    pub code_head_sha: String,
    pub passing_receipt_count: usize,
    pub receipt_sha256s: Vec<String>,
    pub receipt_hashes_truncated: bool,
    pub tests: Vec<QaFunctionalScenarioTestV1>,
    pub truncated: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QaFunctionalScenarioTestV1 {
    pub name: String,
    pub receipt_sha256: String,
    pub recipe_argv_sha256: String,
}

impl QaFunctionalScenarioEvidenceV1 {
    pub(crate) fn disclosure(&self) -> String {
        format!(
            "Validated passing functional tests for approved code head {} ({} receipts; {} safe passing test names). Receipt SHA-256 values{}: {}. Safe test names and approved recipe hashes: {}. {} Test names alone do not establish coverage.",
            self.code_head_sha,
            self.passing_receipt_count,
            self.tests.len(),
            if self.receipt_hashes_truncated {
                " (bounded subset)"
            } else {
                ""
            },
            self.receipt_sha256s.join(", "),
            self.tests
                .iter()
                .map(|test| format!("{} (recipe SHA-256 {})", test.name, test.recipe_argv_sha256))
                .collect::<Vec<_>>()
                .join(", "),
            if self.truncated {
                "The safe test-name or receipt-hash list is truncated or includes omitted unsafe names."
            } else {
                ""
            },
        )
    }
}

impl QaScenarioSourceEvidenceV1 {
    pub(crate) fn with_functional_test_evidence(
        mut self,
        code_head_sha: &str,
        evidence: &[crate::runtime_qa::QaFunctionalTestEvidenceV1],
    ) -> Result<Self, String> {
        self.functional_test_evidence_checked = true;
        if evidence.is_empty() {
            self.reseal()?;
            return Ok(self);
        }
        if !matches!(code_head_sha.len(), 40 | 64)
            || !code_head_sha.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err("functional scenario evidence has an invalid code head".into());
        }

        let mut all_receipt_sha256s = Vec::with_capacity(evidence.len());
        for item in evidence {
            if item.receipt.source_sha != code_head_sha
                || item.receipt.state != crate::project_runtime::RuntimeReceiptState::Passed
                || item.receipt.operation != crate::project_runtime::RuntimeOperation::Test
            {
                return Err(
                    "functional scenario evidence is not passing evidence for the approved head"
                        .into(),
                );
            }
            all_receipt_sha256s.push(digest(
                &serde_json::to_vec(&item.receipt).map_err(|error| error.to_string())?,
            ));
        }
        let receipt_hashes_truncated = all_receipt_sha256s.len() > MAX_RECEIPT_HASHES;
        let receipt_sha256s = all_receipt_sha256s
            .into_iter()
            .take(MAX_RECEIPT_HASHES)
            .collect::<Vec<_>>();
        let mut sized_tests = Vec::new();
        let mut truncated = receipt_hashes_truncated;
        for (item, receipt_hash) in evidence.iter().zip(&receipt_sha256s) {
            for line in &item.named_results {
                let name = line
                    .strip_prefix("test ")
                    .and_then(|result| result.strip_suffix(" ... ok"));
                let Some(name) = name.filter(|name| safe_test_name(name)) else {
                    truncated = true;
                    continue;
                };
                let test = QaFunctionalScenarioTestV1 {
                    name: name.to_owned(),
                    receipt_sha256: receipt_hash.clone(),
                    recipe_argv_sha256: item.approved_recipe_argv_sha256.clone(),
                };
                let json_size = serde_json::to_vec(&test)
                    .map_err(|error| error.to_string())?
                    .len()
                    .saturating_add(1);
                sized_tests.push((test, json_size));
            }
        }
        let mut tests = Vec::new();
        let mut test_list_bytes = 0usize;
        for (test, json_size) in sized_tests {
            if test_list_bytes.saturating_add(json_size) > MAX_TEST_LIST_BYTES {
                truncated = true;
                continue;
            }
            test_list_bytes += json_size;
            tests.push(test);
        }
        let compact = QaFunctionalScenarioEvidenceV1 {
            code_head_sha: code_head_sha.into(),
            passing_receipt_count: evidence.len(),
            receipt_sha256s,
            receipt_hashes_truncated,
            tests,
            truncated,
        };
        if serde_json::to_vec(&compact)
            .map_or(true, |bytes| bytes.len() > MAX_FUNCTIONAL_TEST_BYTES)
        {
            return Err("functional receipt provenance exceeds its byte bound".into());
        }
        self.functional_test_evidence = Some(compact);
        self.reseal()?;
        Ok(self)
    }
}

pub(super) fn safe_test_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':' | b'-' | b'.'))
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
