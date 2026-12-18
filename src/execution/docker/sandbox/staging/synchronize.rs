use super::{
    MAX_ENTRIES, MAX_STAGED_BYTES, ValidatedWorkspace, WorkspaceSnapshot, archive, artifacts,
    failure, sync,
};
use crate::execution::errors::ExecutionError;
use std::path::PathBuf;

pub(crate) fn synchronize(
    workspace: &ValidatedWorkspace,
    snapshot: &WorkspaceSnapshot,
    returned_archive: &[u8],
    budget: u64,
) -> Result<(), ExecutionError> {
    synchronize_with_source_output_policy(workspace, snapshot, returned_archive, budget, &[], None)
        .map(|_| ())
}

#[cfg(test)]
pub(crate) fn synchronize_with_artifacts(
    workspace: &ValidatedWorkspace,
    snapshot: &WorkspaceSnapshot,
    returned_archive: &[u8],
    budget: u64,
    artifact_paths: &[String],
) -> Result<Vec<crate::execution::contract::ArtifactManifestEntryV1>, ExecutionError> {
    synchronize_with_source_output_policy(
        workspace,
        snapshot,
        returned_archive,
        budget,
        artifact_paths,
        None,
    )
}

pub(crate) fn synchronize_with_source_output_policy(
    workspace: &ValidatedWorkspace,
    snapshot: &WorkspaceSnapshot,
    returned_archive: &[u8],
    budget: u64,
    artifact_paths: &[String],
    source_output_paths: Option<&[String]>,
) -> Result<Vec<crate::execution::contract::ArtifactManifestEntryV1>, ExecutionError> {
    synchronize_with_optional_nextest_report(
        workspace,
        snapshot,
        returned_archive,
        budget,
        artifact_paths,
        source_output_paths,
        None,
    )
}

pub(crate) fn synchronize_with_optional_nextest_report(
    workspace: &ValidatedWorkspace,
    snapshot: &WorkspaceSnapshot,
    returned_archive: &[u8],
    budget: u64,
    artifact_paths: &[String],
    source_output_paths: Option<&[String]>,
    _report_store: Option<(PathBuf, String)>,
) -> Result<Vec<crate::execution::contract::ArtifactManifestEntryV1>, ExecutionError> {
    synchronize_with_optional_nextest_report_observation(
        workspace,
        snapshot,
        returned_archive,
        budget,
        artifact_paths,
        source_output_paths,
        _report_store,
    )
    .map(|(artifacts, _)| artifacts)
}

pub(crate) fn synchronize_with_optional_nextest_report_observation(
    workspace: &ValidatedWorkspace,
    snapshot: &WorkspaceSnapshot,
    returned_archive: &[u8],
    budget: u64,
    artifact_paths: &[String],
    source_output_paths: Option<&[String]>,
    _report_store: Option<(PathBuf, String)>,
) -> Result<
    (
        Vec<crate::execution::contract::ArtifactManifestEntryV1>,
        Option<NextestReportObservation>,
    ),
    ExecutionError,
> {
    workspace.revalidate()?;
    let limit = budget.min(MAX_STAGED_BYTES);
    let parsed = archive::parse_returned(returned_archive, limit, MAX_ENTRIES)
        .map_err(|_| failure("Container returned an invalid or oversized workspace archive"))?;
    let artifacts = collect_parsed_artifacts(&parsed, artifact_paths, limit)?;
    let report_observation = nextest_report_observation(&parsed, snapshot, _report_store.is_some());
    #[cfg(target_os = "linux")]
    let mut parsed = parsed;
    #[cfg(target_os = "linux")]
    if artifact_paths.is_empty()
        && source_output_paths.is_none()
        && snapshot.scope_root.is_none()
        && let Some((staging_root, execution_id)) = _report_store
    {
        retain_new_nextest_report(
            &mut parsed,
            &snapshot.manifest,
            &staging_root,
            &execution_id,
        );
    }
    let mut entries = if let Some(scope) = &snapshot.scope_root
        && scope != std::path::Path::new(".")
    {
        parsed
            .into_iter()
            .map(|(path, entry)| (scope.join(path), entry))
            .collect()
    } else {
        parsed
    };
    if let Some(scope) = &snapshot.scope_root
        && scope != std::path::Path::new(".")
    {
        // A scoped archive starts at the target root. Preserve its host-side
        // ancestor directories in the returned manifest so allowlist checks
        // do not mistake them for deletions outside the target.
        for ancestor in scope
            .ancestors()
            .filter(|path| !path.as_os_str().is_empty())
        {
            entries
                .entry(ancestor.to_path_buf())
                .or_insert_with(|| archive::ReturnedEntry {
                    fingerprint: archive::Fingerprint::Directory,
                    bytes: Vec::new(),
                    mode: 0o755,
                });
        }
    }
    sync::apply_entries(
        workspace.root(),
        workspace.root_identity(),
        workspace.git_identity(),
        &snapshot.manifest,
        entries,
        limit,
        source_output_paths,
    )
    .map_err(|error| failure(&error))?;
    Ok((artifacts, report_observation))
}

#[derive(Clone, Debug)]
pub(crate) struct NextestReportObservation {
    pub(crate) sha256: String,
    pub(crate) size_bytes: u64,
}

#[cfg(target_os = "linux")]
fn nextest_report_observation(
    parsed: &std::collections::BTreeMap<PathBuf, archive::ReturnedEntry>,
    snapshot: &WorkspaceSnapshot,
    eligible: bool,
) -> Option<NextestReportObservation> {
    if !eligible {
        return None;
    }
    let baseline = &snapshot.manifest;
    let path = PathBuf::from("target/nextest/default/nextest.xml");
    let archive::Fingerprint::File {
        size: baseline_size,
        mode: baseline_mode,
        ..
    } = baseline.get(&path)?
    else {
        return None;
    };
    if *baseline_size > super::nextest_report_store::MAX_REPORT_BYTES {
        return None;
    }
    // The report is the sole expected difference after Nextest. Every path,
    // kind, and file mode must still match the trusted pre-execution snapshot.
    if parsed.len() != baseline.len() || baseline.keys().any(|path| !parsed.contains_key(path)) {
        return None;
    }
    for (baseline_path, baseline_fingerprint) in baseline {
        let returned = parsed.get(baseline_path)?;
        if baseline_path == &path {
            let archive::Fingerprint::File { mode, size, .. } = &returned.fingerprint else {
                return None;
            };
            if mode != baseline_mode || *size > super::nextest_report_store::MAX_REPORT_BYTES {
                return None;
            }
        } else if &returned.fingerprint != baseline_fingerprint {
            return None;
        }
    }
    let entry = parsed.get(&path)?;
    let archive::Fingerprint::File { sha256, size, mode } = &entry.fingerprint else {
        return None;
    };
    (*mode == *baseline_mode && *size <= super::nextest_report_store::MAX_REPORT_BYTES).then(|| {
        NextestReportObservation {
            sha256: sha256.clone(),
            size_bytes: *size,
        }
    })
}

#[cfg(not(target_os = "linux"))]
fn nextest_report_observation(
    _parsed: &std::collections::BTreeMap<PathBuf, archive::ReturnedEntry>,
    _snapshot: &WorkspaceSnapshot,
    _eligible: bool,
) -> Option<NextestReportObservation> {
    None
}

#[cfg(target_os = "linux")]
fn retain_new_nextest_report(
    parsed: &mut std::collections::BTreeMap<PathBuf, archive::ReturnedEntry>,
    baseline: &archive::Manifest,
    staging_root: &std::path::Path,
    execution_id: &str,
) {
    // Tracked or otherwise preexisting reports retain ordinary stage-out semantics.
    let report = PathBuf::from("target/nextest/default/nextest.xml");
    if baseline.contains_key(&report) {
        return;
    }
    let Some(entry) = parsed.get(&report) else {
        return;
    };
    if !matches!(&entry.fingerprint, archive::Fingerprint::File { size, .. } if *size <= super::nextest_report_store::MAX_REPORT_BYTES)
    {
        return;
    }
    let ancestors = ["target", "target/nextest", "target/nextest/default"].map(PathBuf::from);
    if ancestors.iter().any(|path| {
        !matches!(parsed.get(path), Some(entry) if entry.fingerprint == archive::Fingerprint::Directory)
    }) {
        return;
    }
    if super::nextest_report_store::store(staging_root, execution_id, &entry.bytes).is_err() {
        return;
    }
    parsed.remove(&report);
    for ancestor in ancestors.into_iter().rev() {
        let empty = !parsed
            .keys()
            .any(|path| path != &ancestor && path.starts_with(&ancestor));
        if empty && !baseline.contains_key(&ancestor) {
            parsed.remove(&ancestor);
        }
    }
}

pub(crate) fn collect_artifacts(
    returned_archive: &[u8],
    budget: u64,
    artifact_paths: &[String],
) -> Result<Vec<crate::execution::contract::ArtifactManifestEntryV1>, ExecutionError> {
    let limit = budget.min(MAX_STAGED_BYTES);
    let parsed = archive::parse_returned(returned_archive, limit, MAX_ENTRIES)
        .map_err(|_| failure("Container returned an invalid or oversized workspace archive"))?;
    collect_parsed_artifacts(&parsed, artifact_paths, limit)
}

fn collect_parsed_artifacts(
    parsed: &std::collections::BTreeMap<PathBuf, archive::ReturnedEntry>,
    artifact_paths: &[String],
    limit: u64,
) -> Result<Vec<crate::execution::contract::ArtifactManifestEntryV1>, ExecutionError> {
    artifacts::collect(parsed, artifact_paths, limit)
        .map_err(|_| failure("Container did not return the requested bounded artifacts"))
}
