use super::{QaScenarioSourceEvidenceV1, digest};

impl QaScenarioSourceEvidenceV1 {
    pub(crate) fn disclosure_items(&self) -> Vec<String> {
        self.approved_requirement_context
            .as_ref()
            .map(|context| context.content.clone())
            .into_iter()
            .chain(
                self.functional_test_evidence
                    .iter()
                    .map(|tests| tests.disclosure()),
            )
            .collect()
    }

    pub(crate) fn matches_legacy_without_functional_evidence(&self, legacy: &Self) -> bool {
        if legacy.functional_test_evidence_checked || legacy.functional_test_evidence.is_some() {
            return false;
        }
        let mut projected = self.clone();
        projected.functional_test_evidence = None;
        projected.functional_test_evidence_checked = false;
        projected.reseal().is_ok() && projected == *legacy
    }

    pub(crate) fn validate_for(
        &self,
        request: &super::super::super::QaRunRequestV1,
    ) -> Result<(), String> {
        request.validate()?;
        self.validate_integrity()?;
        if self
            .approved_requirement_context
            .as_ref()
            .is_some_and(|context| {
                context.feature_uid != request.feature_uid
                    || context.approved_spec_hash != request.approved_spec_hash
            })
        {
            return Err(
                "approved lifecycle requirement context does not match the QA request".into(),
            );
        }
        if self
            .functional_test_evidence
            .as_ref()
            .is_some_and(|functional| functional.code_head_sha != request.code_head_sha)
        {
            return Err(
                "functional scenario evidence does not match the QA request code head".into(),
            );
        }
        Ok(())
    }

    pub(super) fn validate_integrity(&self) -> Result<(), String> {
        if self.artifacts.is_empty() || self.artifacts.len() > super::MAX_ARTIFACTS {
            return Err("scenario synthesis evidence has no bounded build artifacts".into());
        }
        if self.functional_test_evidence.is_some() && !self.functional_test_evidence_checked {
            return Err("functional scenario evidence was not marked as freshly collected".into());
        }
        let mut total = self.operator_feedback.as_ref().map_or(0, String::len);
        if self.operator_feedback.as_ref().is_some_and(|note| {
            note.trim().is_empty()
                || note.len() > Self::MAX_COMBINED_FEEDBACK_BYTES
                || note.contains('\0')
        }) {
            return Err("scenario synthesis feedback is invalid or oversized".into());
        }
        let mut previous: Option<&str> = None;
        for artifact in &self.artifacts {
            let bytes = artifact.content.as_bytes();
            total = total.saturating_add(bytes.len());
            if artifact.path.is_empty()
                || artifact.sha256 != digest(bytes)
                || bytes.is_empty()
                || bytes.len() > super::MAX_ARTIFACT_BYTES
                || total > super::MAX_TOTAL_BYTES
                || previous.is_some_and(|path| path >= artifact.path.as_str())
            {
                return Err("scenario synthesis artifact evidence is invalid or oversized".into());
            }
            previous = Some(&artifact.path);
        }
        if let Some(context) = &self.approved_requirement_context {
            if context.feature_uid.is_empty()
                || context.approved_spec_hash.len() != 64
                || !context
                    .approved_spec_hash
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit())
                || context.content.trim().is_empty()
                || context.content.len() > super::MAX_APPROVED_CONTEXT_BYTES
                || context.sha256 != digest(context.content.as_bytes())
            {
                return Err(
                    "approved lifecycle requirement context is invalid or oversized".into(),
                );
            }
            total = total.saturating_add(context.content.len());
            if total > super::MAX_TOTAL_BYTES {
                return Err("scenario synthesis evidence exceeds its total byte bound".into());
            }
        }
        if let Some(functional) = &self.functional_test_evidence {
            let encoded = serde_json::to_vec(functional).map_err(|error| error.to_string())?;
            let receipt_hashes = functional
                .receipt_sha256s
                .iter()
                .map(String::as_str)
                .collect::<std::collections::BTreeSet<_>>();
            if !matches!(functional.code_head_sha.len(), 40 | 64)
                || !functional
                    .code_head_sha
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit())
                || functional.passing_receipt_count == 0
                || functional.receipt_sha256s.is_empty()
                || functional.receipt_sha256s.len() > functional.passing_receipt_count
                || (!functional.receipt_hashes_truncated
                    && functional.receipt_sha256s.len() != functional.passing_receipt_count)
                || (functional.receipt_hashes_truncated && !functional.truncated)
                || encoded.len() > super::functional::MAX_FUNCTIONAL_TEST_BYTES
                || functional.receipt_sha256s.iter().any(|hash| {
                    hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
                || receipt_hashes.len() != functional.receipt_sha256s.len()
                || functional.tests.iter().any(|test| {
                    !super::functional::safe_test_name(&test.name)
                        || !receipt_hashes.contains(test.receipt_sha256.as_str())
                        || test.recipe_argv_sha256.len() != 64
                        || !test
                            .recipe_argv_sha256
                            .bytes()
                            .all(|byte| byte.is_ascii_hexdigit())
                })
            {
                return Err("functional scenario evidence is invalid or oversized".into());
            }
            total = total.saturating_add(encoded.len());
            if total > super::MAX_TOTAL_BYTES {
                return Err("scenario synthesis evidence exceeds its total byte bound".into());
            }
        }
        let mut unsigned = self.clone();
        let expected = unsigned.sha256.clone();
        unsigned.sha256.clear();
        if expected != digest(&serde_json::to_vec(&unsigned).map_err(|error| error.to_string())?) {
            return Err("scenario synthesis evidence digest does not match its content".into());
        }
        Ok(())
    }
}
