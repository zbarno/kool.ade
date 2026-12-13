//! Controller-owned passwd compatibility for one exact local verification image.
#[cfg(target_os = "linux")]
mod linux {
    use std::{
        fs::OpenOptions,
        io::Write,
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
    };

    use bollard::models::ContainerCreateBody;

    use crate::execution::{
        contract::{ExecutionModeV1, ExecutionRequestV1},
        docker::images::{RuntimeProfile, SelectedImage},
        errors::{ExecutionError, ExecutionErrorKind},
    };

    const IMAGE_REFERENCE: &str = "docker.io/library/rust@sha256:c49256cbe5ea0188bc658a689500d70c41eb51f009a7a7be209caf60a944f3ec";
    const IMAGE_DIGEST: &str =
        "sha256:c49256cbe5ea0188bc658a689500d70c41eb51f009a7a7be209caf60a944f3ec";
    const PASSWD: &[u8] = b"root:x:0:0:root:/root:/usr/sbin/nologin\nexecutor:x:10001:10001:executor:/home/executor:/usr/sbin/nologin\n";

    pub(crate) struct LocalVerificationPasswd {
        _directory: tempfile::TempDir,
    }

    impl LocalVerificationPasswd {
        pub(crate) fn attach_if_eligible(
            body: &mut ContainerCreateBody,
            request: &ExecutionRequestV1,
            image: &SelectedImage,
            staged_quality_tools: bool,
        ) -> Result<Option<Self>, ExecutionError> {
            if !eligible(request, image, staged_quality_tools)
                || !has_nextest_scratch(body)
                || request.argv != ["sh", "-s"]
                || !request
                    .stdin
                    .as_deref()
                    .is_some_and(crate::execution::docker::sandbox::bounded_cargo::uses_locked_rust_verification_nextest)
            {
                return Ok(None);
            }
            let directory = tempfile::Builder::new()
                .prefix("koolade-passwd-")
                .tempdir()
                .map_err(|_| unavailable())?;
            std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700))
                .map_err(|_| unavailable())?;
            let path = directory.path().join("passwd");
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o444)
                .open(&path)
                .map_err(|_| unavailable())?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444))
                .map_err(|_| unavailable())?;
            file.write_all(PASSWD).map_err(|_| unavailable())?;
            file.sync_all().map_err(|_| unavailable())?;
            super::super::private_files::append_local_verification_passwd(body, &path)?;
            Ok(Some(Self {
                _directory: directory,
            }))
        }

        #[cfg(test)]
        pub(crate) fn path(&self) -> std::path::PathBuf {
            self._directory.path().join("passwd")
        }
    }

    fn unavailable() -> ExecutionError {
        ExecutionError::new(
            ExecutionErrorKind::EnvironmentUnavailable,
            "Could not prepare local verification passwd mount",
            false,
        )
    }

    fn has_nextest_scratch(body: &ContainerCreateBody) -> bool {
        let Some(host) = body.host_config.as_ref() else {
            return false;
        };
        let Some(tmpfs) = host.tmpfs.as_ref() else {
            return false;
        };
        let Some(scratch) = tmpfs.get("/t") else {
            return false;
        };
        let has_private_files_mount = host.mounts.as_ref().is_some_and(|mounts| {
            mounts
                .iter()
                .any(|mount| mount.target.as_deref() == Some(super::super::PRIVATE_FILES_TARGET))
        });
        scratch.split(',').any(|part| part == "mode=0700")
            && scratch.split(',').any(|part| part == "uid=10001")
            && scratch.split(',').any(|part| part == "gid=10001")
            && body
                .env
                .as_ref()
                .is_some_and(|env| env.iter().any(|item| item == "TMPDIR=/t"))
            && !has_private_files_mount
    }

    fn eligible(
        request: &ExecutionRequestV1,
        image: &SelectedImage,
        staged_quality_tools: bool,
    ) -> bool {
        request.target == crate::execution::contract::ExecutionTarget::local()
            && request.mode == ExecutionModeV1::Verification
            && request.policy.workspace_write_scope().is_none()
            && request.policy.approved_recipe_command().is_none()
            && !request.private_files_attached
            && staged_quality_tools
            && image.profile == RuntimeProfile::Rust
            && image.reference == IMAGE_REFERENCE
            && image.digest == IMAGE_DIGEST
    }
}

#[cfg(target_os = "linux")]
pub(crate) use linux::LocalVerificationPasswd;
