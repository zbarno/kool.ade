use std::io::Read;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::super::QaRunRequestV1;

const MAX_ARTIFACTS: usize = 32;
const MAX_ARTIFACT_BYTES: usize = 12 * 1024;
const MAX_TOTAL_BYTES: usize = 256 * 1024;
const MAX_APPROVED_CONTEXT_BYTES: usize = 12 * 1024;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QaApprovedRequirementContextV1 {
    pub feature_uid: String,
    pub approved_spec_hash: String,
    pub content: String,
    pub sha256: String,
}

mod desktop_executable;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QaScenarioArtifactEvidenceV1 {
    pub path: String,
    pub content: String,
    pub sha256: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QaScenarioSourceEvidenceV1 {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator_feedback: Option<String>,
    pub artifacts: Vec<QaScenarioArtifactEvidenceV1>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_requirement_context: Option<QaApprovedRequirementContextV1>,
    pub sha256: String,
}

impl QaScenarioSourceEvidenceV1 {
    pub(crate) const MAX_FEEDBACK_SOURCE_BYTES: usize = 4096;
    pub(crate) const OBSERVATIONS_SEPARATOR: &'static str = "\n\nObserved build controls:\n";

    const MAX_COMBINED_FEEDBACK_BYTES: usize =
        2 * Self::MAX_FEEDBACK_SOURCE_BYTES + Self::OBSERVATIONS_SEPARATOR.len();

    pub(crate) fn with_approved_requirement_context(
        mut self,
        feature_uid: String,
        approved_spec_hash: String,
        content: String,
    ) -> Result<Self, String> {
        if content.trim().is_empty() || content.len() > MAX_APPROVED_CONTEXT_BYTES {
            return Err("approved requirement evidence is empty or exceeds its byte bound".into());
        }
        self.approved_requirement_context = Some(QaApprovedRequirementContextV1 {
            feature_uid,
            approved_spec_hash,
            sha256: digest(content.as_bytes()),
            content,
        });
        self.sha256.clear();
        self.sha256 = digest(&serde_json::to_vec(&self).map_err(|e| e.to_string())?);
        self.validate_integrity()?;
        Ok(self)
    }

    pub(crate) fn from_git_fixture(
        task_clone: &std::path::Path,
        artifact_paths: &[String],
        artifact_hashes: &std::collections::BTreeMap<String, String>,
        path: &str,
    ) -> Result<Self, String> {
        let build_digest = artifact_hashes
            .get(path)
            .ok_or("Desktop QA Git fixture is absent from the passing build receipt")?;
        if build_digest.len() != 64 || !build_digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("Desktop QA Git fixture has an invalid build receipt digest".into());
        }
        let destination = crate::runtime_qa::desktop_git_fixture::PRIVATE_CHECKOUT;
        let content = format!(
            "The passing build receipt binds this Git bundle to SHA-256 {build_digest}. The isolated Desktop QA driver opens its local main branch at {destination}. The fixture has no live publication service or provider credentials."
        );
        let mut artifacts = vec![QaScenarioArtifactEvidenceV1 {
            path: path.into(),
            sha256: digest(content.as_bytes()),
            content,
        }];
        let notes_path = format!("{path}.md");
        if artifact_paths.contains(&notes_path) {
            let notes = Self::from_prepared(task_clone, &[notes_path], artifact_hashes)?;
            artifacts.extend(notes.artifacts);
        }
        Self::seal(artifacts)
    }

    pub(crate) fn from_prepared(
        task_clone: &std::path::Path,
        artifact_paths: &[String],
        artifact_hashes: &std::collections::BTreeMap<String, String>,
    ) -> Result<Self, String> {
        let root = task_clone
            .canonicalize()
            .map_err(|error| format!("verified Runtime QA task clone is unavailable: {error}"))?;
        if artifact_paths.is_empty() || artifact_paths.len() > MAX_ARTIFACTS {
            return Err(
                "the approved build has no bounded text artifacts for scenario synthesis".into(),
            );
        }
        let mut total = 0usize;
        let mut artifacts = Vec::with_capacity(artifact_paths.len());
        for relative in artifact_paths {
            let path = std::path::Path::new(relative);
            if path.is_absolute()
                || path
                    .components()
                    .any(|component| !matches!(component, std::path::Component::Normal(_)))
            {
                return Err("approved build artifact path is not repository-relative".into());
            }
            let mut cursor = root.clone();
            for component in path.components() {
                cursor.push(component.as_os_str());
                let metadata = std::fs::symlink_metadata(&cursor)
                    .map_err(|error| format!("approved build artifact is unavailable: {error}"))?;
                if metadata.file_type().is_symlink() {
                    return Err(
                        "scenario synthesis does not follow symlinked build artifacts".into(),
                    );
                }
            }
            let resolved = cursor.canonicalize().map_err(|error| error.to_string())?;
            if !resolved.starts_with(&root) || !resolved.is_file() {
                return Err(
                    "approved build artifact escaped the task clone or is not a file".into(),
                );
            }
            let metadata = std::fs::metadata(&resolved).map_err(|error| error.to_string())?;
            if metadata.len() == 0 || metadata.len() > MAX_ARTIFACT_BYTES as u64 {
                return Err(
                    "approved build text artifacts exceed scenario synthesis limits".into(),
                );
            }
            let mut bytes = Vec::with_capacity(metadata.len() as usize);
            std::fs::File::open(&resolved)
                .and_then(|file| {
                    file.take(MAX_ARTIFACT_BYTES as u64 + 1)
                        .read_to_end(&mut bytes)
                })
                .map_err(|error| error.to_string())?;
            if bytes.len() as u64 != metadata.len() {
                return Err("approved build artifact changed while being read".into());
            }
            total = total.saturating_add(bytes.len());
            if bytes.is_empty() || bytes.len() > MAX_ARTIFACT_BYTES || total > MAX_TOTAL_BYTES {
                return Err(
                    "approved build text artifacts exceed scenario synthesis limits".into(),
                );
            }
            let content = String::from_utf8(bytes.clone()).map_err(|_| {
                "binary build artifacts cannot ground QA scenario synthesis".to_owned()
            })?;
            if content.contains('\0') {
                return Err("build artifact contains invalid text".into());
            }
            let sha256 = digest(&bytes);
            if artifact_hashes.get(relative) != Some(&sha256) {
                return Err("approved build artifact changed since its passing receipt".into());
            }
            artifacts.push(QaScenarioArtifactEvidenceV1 {
                path: relative.clone(),
                content,
                sha256,
            });
        }
        Self::seal(artifacts)
    }

    fn seal(mut artifacts: Vec<QaScenarioArtifactEvidenceV1>) -> Result<Self, String> {
        artifacts.sort_by(|left, right| left.path.cmp(&right.path));
        let mut evidence = Self {
            artifacts,
            operator_feedback: None,
            approved_requirement_context: None,
            sha256: String::new(),
        };
        evidence.sha256 =
            digest(&serde_json::to_vec(&evidence).map_err(|error| error.to_string())?);
        Ok(evidence)
    }

    pub(crate) fn with_feedback(mut self, feedback: Option<String>) -> Result<Self, String> {
        if let Some(note) = feedback {
            if note.trim().is_empty()
                || note.len() > Self::MAX_COMBINED_FEEDBACK_BYTES
                || note.contains('\0')
            {
                return Err("invalid scenario revision feedback".into());
            }
            self.operator_feedback = Some(note);
            self.sha256.clear();
            self.sha256 = digest(&serde_json::to_vec(&self).map_err(|error| error.to_string())?);
        }
        self.validate_integrity()?;
        Ok(self)
    }

    pub(crate) fn validate_for(&self, request: &QaRunRequestV1) -> Result<(), String> {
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
        Ok(())
    }

    fn validate_integrity(&self) -> Result<(), String> {
        if self.artifacts.is_empty() || self.artifacts.len() > MAX_ARTIFACTS {
            return Err("scenario synthesis evidence has no bounded build artifacts".into());
        }
        let mut total = 0usize;
        if self.operator_feedback.as_ref().is_some_and(|note| {
            note.trim().is_empty()
                || note.len() > Self::MAX_COMBINED_FEEDBACK_BYTES
                || note.contains('\0')
        }) {
            return Err("scenario synthesis feedback is invalid or oversized".into());
        }
        total = total.saturating_add(self.operator_feedback.as_ref().map_or(0, String::len));
        let mut previous: Option<&str> = None;
        for artifact in &self.artifacts {
            let bytes = artifact.content.as_bytes();
            total += bytes.len();
            if artifact.path.is_empty()
                || artifact.sha256 != digest(bytes)
                || bytes.is_empty()
                || bytes.len() > MAX_ARTIFACT_BYTES
                || total > MAX_TOTAL_BYTES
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
                || context.content.len() > MAX_APPROVED_CONTEXT_BYTES
                || context.sha256 != digest(context.content.as_bytes())
            {
                return Err(
                    "approved lifecycle requirement context is invalid or oversized".into(),
                );
            }
            total = total.saturating_add(context.content.len());
            if total > MAX_TOTAL_BYTES {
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

#[cfg(test)]
pub(super) fn test_fixture() -> QaScenarioSourceEvidenceV1 {
    test_fixture_with_content("<main>approved page</main>")
}

#[cfg(test)]
pub(super) fn test_fixture_with_content(content: &str) -> QaScenarioSourceEvidenceV1 {
    QaScenarioSourceEvidenceV1::seal(vec![QaScenarioArtifactEvidenceV1 {
        path: "dist/index.html".into(),
        content: content.to_owned(),
        sha256: digest(content.as_bytes()),
    }])
    .unwrap()
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[cfg(test)]
mod tests;
