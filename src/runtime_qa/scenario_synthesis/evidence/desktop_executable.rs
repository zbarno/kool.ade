use super::*;
use std::io::Read;

const MAX_DESKTOP_EXECUTABLE_BYTES: u64 =
    crate::runtime_qa::MAX_VERIFIED_DESKTOP_EXECUTABLE_BYTES as u64;

impl QaScenarioSourceEvidenceV1 {
    pub(crate) fn from_desktop_executable(
        task_clone: &std::path::Path,
        executable_path: &str,
        artifact_paths: &[String],
        artifact_hashes: &std::collections::BTreeMap<String, String>,
    ) -> Result<Option<Self>, String> {
        if artifact_paths
            .iter()
            .filter(|path| path.as_str() == executable_path)
            .count()
            != 1
        {
            return Err(
                "Desktop QA startup executable is not unique in the approved artifact set".into(),
            );
        }
        let expected_digest = artifact_hashes
            .get(executable_path)
            .ok_or("Desktop QA startup executable is absent from the passing build receipt")?;
        if expected_digest.len() != 64
            || !expected_digest.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err("Desktop QA startup executable has an invalid build receipt digest".into());
        }

        let root_metadata = std::fs::symlink_metadata(task_clone)
            .map_err(|_| "verified Runtime QA task clone is unavailable")?;
        if root_metadata.file_type().is_symlink() || !root_metadata.is_dir() {
            return Err("verified Runtime QA task clone must be a real directory".into());
        }
        let root = task_clone
            .canonicalize()
            .map_err(|_| "verified Runtime QA task clone is unavailable")?;
        let relative = std::path::Path::new(executable_path);
        if relative.is_absolute()
            || relative
                .components()
                .any(|component| !matches!(component, std::path::Component::Normal(_)))
        {
            return Err("Desktop QA startup executable path is not repository-relative".into());
        }
        let mut cursor = root.clone();
        for component in relative.components() {
            cursor.push(component.as_os_str());
            let metadata = std::fs::symlink_metadata(&cursor)
                .map_err(|_| "Desktop QA startup executable is unavailable")?;
            if metadata.file_type().is_symlink() {
                return Err("scenario synthesis does not follow symlinked build artifacts".into());
            }
        }
        let resolved = cursor
            .canonicalize()
            .map_err(|_| "Desktop QA startup executable is unavailable")?;
        if !resolved.starts_with(&root) {
            return Err("Desktop QA startup executable escaped the task clone".into());
        }
        let before = std::fs::metadata(&resolved)
            .map_err(|_| "Desktop QA startup executable is unavailable")?;
        if !before.is_file() {
            return Err("Desktop QA startup executable is not a regular file".into());
        }
        if before.len() == 0 || before.len() > MAX_DESKTOP_EXECUTABLE_BYTES {
            return Err(
                "Desktop QA startup executable exceeds scenario evidence size limits".into(),
            );
        }

        // Hash only the receipt-selected executable. The stream is capped even if the
        // file grows while it is being read; no executable bytes enter model evidence.
        #[cfg(target_os = "linux")]
        let mut file = {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
                .open(&resolved)
                .map_err(|_| "Desktop QA startup executable could not be opened")?
        };
        #[cfg(not(target_os = "linux"))]
        let mut file = std::fs::File::open(&resolved)
            .map_err(|_| "Desktop QA startup executable could not be opened")?;
        let opened = file
            .metadata()
            .map_err(|_| "Desktop QA startup executable could not be verified")?;
        if !opened.is_file() || opened.len() != before.len() {
            return Err("Desktop QA startup executable changed while opening".into());
        }
        let mut elf_header = [0u8; 4];
        file.read_exact(&mut elf_header)
            .map_err(|_| "Desktop QA startup executable could not be inspected")?;
        if elf_header != *b"\x7fELF" {
            return Ok(None);
        }
        let mut hasher = Sha256::new();
        let mut size = elf_header.len() as u64;
        hasher.update(elf_header);
        let mut buffer = [0u8; 16 * 1024];
        loop {
            let count = file
                .by_ref()
                .take((MAX_DESKTOP_EXECUTABLE_BYTES - size + 1).min(buffer.len() as u64))
                .read(&mut buffer)
                .map_err(|_| "Desktop QA startup executable could not be hashed")?;
            if count == 0 {
                break;
            }
            size += count as u64;
            if size > MAX_DESKTOP_EXECUTABLE_BYTES {
                return Err(
                    "Desktop QA startup executable exceeds scenario evidence size limits".into(),
                );
            }
            hasher.update(&buffer[..count]);
        }
        let after = file
            .metadata()
            .map_err(|_| "Desktop QA startup executable could not be verified")?;
        let actual_digest = format!("{:x}", hasher.finalize());
        if !after.is_file() || before.len() != size || after.len() != size {
            return Err(
                "Desktop QA startup executable changed while its receipt was verified".into(),
            );
        }
        if expected_digest != &actual_digest {
            return Err(
                "Desktop QA startup executable changed since its passing build receipt".into(),
            );
        }

        let content = format!(
            "The passing Linux Desktop build receipt binds the startup executable to SHA-256 {actual_digest} and size {size} bytes. The executable was streamed only to verify its digest; its bytes were not decoded or supplied. This metadata makes no claims about the user interface."
        );
        let mut artifacts = vec![QaScenarioArtifactEvidenceV1 {
            path: executable_path.into(),
            sha256: digest(content.as_bytes()),
            content,
        }];
        let other_paths = artifact_paths
            .iter()
            .filter(|path| path.as_str() != executable_path)
            .cloned()
            .collect::<Vec<_>>();
        if !other_paths.is_empty() {
            artifacts
                .extend(Self::from_prepared(task_clone, &other_paths, artifact_hashes)?.artifacts);
        }
        let evidence = Self::seal(artifacts)?;
        evidence.validate_integrity()?;
        Ok(Some(evidence))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hashes(path: &str, bytes: &[u8]) -> std::collections::BTreeMap<String, String> {
        [(path.to_owned(), digest(bytes))].into()
    }

    #[test]
    fn desktop_evidence_contains_only_receipt_bound_metadata() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("bin")).unwrap();
        let bytes = b"\x7fELF synthetic executable payload";
        std::fs::write(temp.path().join("bin/app"), bytes).unwrap();
        let paths = vec!["bin/app".to_owned()];
        let evidence = QaScenarioSourceEvidenceV1::from_desktop_executable(
            temp.path(),
            "bin/app",
            &paths,
            &hashes("bin/app", bytes),
        )
        .unwrap()
        .unwrap();
        evidence.validate_integrity().unwrap();
        let content = &evidence.artifacts[0].content;
        assert!(content.contains(&digest(bytes)));
        assert!(content.contains("bytes were not decoded or supplied"));
        assert!(!content.contains("synthetic executable payload"));
    }

    #[test]
    fn non_elf_desktop_artifacts_keep_the_receipt_verified_text_path() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("bin")).unwrap();
        let path = "bin/app";
        let bytes = b"#!/bin/sh\necho approved\n";
        std::fs::write(temp.path().join(path), bytes).unwrap();
        let paths = vec![path.to_owned()];
        let hashes = hashes(path, bytes);
        assert!(
            QaScenarioSourceEvidenceV1::from_desktop_executable(temp.path(), path, &paths, &hashes)
                .unwrap()
                .is_none()
        );
        let text = QaScenarioSourceEvidenceV1::from_prepared(temp.path(), &paths, &hashes).unwrap();
        assert_eq!(text.artifacts[0].content.as_bytes(), bytes);
    }

    #[test]
    fn desktop_evidence_rejects_changed_unlisted_escaping_and_oversized_files() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("bin")).unwrap();
        let path = "bin/app";
        std::fs::write(temp.path().join(path), b"\x7fELFchanged").unwrap();
        let paths = vec![path.to_owned()];
        assert!(
            QaScenarioSourceEvidenceV1::from_desktop_executable(
                temp.path(),
                path,
                &paths,
                &hashes(path, b"\x7fELFreceipt bytes")
            )
            .is_err()
        );
        assert!(
            QaScenarioSourceEvidenceV1::from_desktop_executable(
                temp.path(),
                "bin",
                &["bin".to_owned()],
                &hashes("bin", b""),
            )
            .is_err()
        );
        assert!(
            QaScenarioSourceEvidenceV1::from_desktop_executable(
                temp.path(),
                path,
                &[],
                &hashes(path, b"\x7fELFchanged")
            )
            .is_err()
        );
        assert!(
            QaScenarioSourceEvidenceV1::from_desktop_executable(
                temp.path(),
                "../outside",
                &paths,
                &hashes("../outside", b"changed")
            )
            .is_err()
        );
        std::fs::OpenOptions::new()
            .write(true)
            .open(temp.path().join(path))
            .unwrap()
            .set_len(MAX_DESKTOP_EXECUTABLE_BYTES + 1)
            .unwrap();
        assert!(
            QaScenarioSourceEvidenceV1::from_desktop_executable(
                temp.path(),
                path,
                &paths,
                &hashes(path, b"changed")
            )
            .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn desktop_evidence_rejects_symlinks() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("bin")).unwrap();
        std::fs::write(temp.path().join("real-app"), b"payload").unwrap();
        std::os::unix::fs::symlink(temp.path().join("real-app"), temp.path().join("bin/app"))
            .unwrap();
        let path = "bin/app";
        assert!(
            QaScenarioSourceEvidenceV1::from_desktop_executable(
                temp.path(),
                path,
                &[path.to_owned()],
                &hashes(path, b"payload"),
            )
            .is_err()
        );
    }
}
