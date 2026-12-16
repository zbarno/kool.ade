#[cfg(any(target_os = "linux", all(test, unix)))]
use super::git_access;
#[cfg(unix)]
use super::workspace_identity;
use super::{ValidatedWorkspace, denied};
use crate::execution::errors::ExecutionError;

impl ValidatedWorkspace {
    #[cfg(any(target_os = "linux", all(test, unix)))]
    pub(super) fn git_metadata_readable_to_rootless_user(&self) -> bool {
        git_access::readable(self)
    }

    #[cfg(unix)]
    pub(super) fn open_git_directory_pinned(
        &self,
        components: &[&str],
    ) -> Result<std::fs::File, ExecutionError> {
        use std::{
            ffi::CString,
            os::fd::{AsRawFd, FromRawFd},
        };
        validate_components(components)?;
        let root_name = CString::new(self.root.as_os_str().as_encoded_bytes())
            .map_err(|_| denied("Task clone path is invalid"))?;
        let root_fd = unsafe {
            libc::open(
                root_name.as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_DIRECTORY,
            )
        };
        if root_fd < 0 {
            return Err(denied(
                "Task clone identity changed before Git metadata access",
            ));
        }
        let root = unsafe { std::fs::File::from_raw_fd(root_fd) };
        if !workspace_identity::matches_file_identity(&root, &self.root_identity) {
            return Err(denied(
                "Task clone identity changed before Git metadata access",
            ));
        }
        let git_name = CString::new(".git").unwrap();
        let git_fd = unsafe {
            libc::openat(
                root.as_raw_fd(),
                git_name.as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_DIRECTORY,
            )
        };
        if git_fd < 0 {
            return Err(denied("Task clone Git metadata identity changed"));
        }
        let mut current = unsafe { std::fs::File::from_raw_fd(git_fd) };
        if !workspace_identity::matches_file_identity(&current, &self.git_identity) {
            return Err(denied("Task clone Git metadata identity changed"));
        }
        for component in components {
            let name = CString::new(*component)
                .map_err(|_| denied("Task clone Git metadata path is invalid"))?;
            let fd = unsafe {
                libc::openat(
                    current.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_DIRECTORY,
                )
            };
            if fd < 0 {
                return Err(denied("Task clone Git directory is unavailable"));
            }
            current = unsafe { std::fs::File::from_raw_fd(fd) };
        }
        Ok(current)
    }

    #[cfg(unix)]
    pub(super) fn open_git_file_pinned(
        &self,
        components: &[&str],
    ) -> Result<std::fs::File, ExecutionError> {
        use std::os::{fd::AsRawFd, unix::fs::MetadataExt};
        if components.is_empty() {
            return Err(denied("Task clone Git metadata path is invalid"));
        }
        validate_components(components)?;
        let parent = self.open_git_directory_pinned(&components[..components.len() - 1])?;
        let name = std::ffi::CString::new(*components.last().unwrap())
            .map_err(|_| denied("Task clone Git metadata path is invalid"))?;
        let fd = unsafe {
            libc::openat(
                parent.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
            )
        };
        if fd < 0 {
            return Err(denied("Task clone Git metadata is unavailable"));
        }
        use std::os::fd::FromRawFd;
        let file = unsafe { std::fs::File::from_raw_fd(fd) };
        let metadata = file
            .metadata()
            .map_err(|_| denied("Task clone Git metadata is unavailable"))?;
        #[cfg(unix)]
        if !metadata.is_file() || metadata.nlink() != 1 {
            return Err(denied("Task clone Git metadata is unsafe"));
        }
        Ok(file)
    }

    #[cfg(unix)]
    pub(super) fn git_file_exists_pinned(
        &self,
        components: &[&str],
    ) -> Result<bool, ExecutionError> {
        use std::{
            ffi::CString,
            os::fd::{AsRawFd, FromRawFd},
        };
        if components.is_empty() {
            return Err(denied("Task clone Git metadata path is invalid"));
        }
        validate_components(components)?;
        let root_name = CString::new(self.root.as_os_str().as_encoded_bytes())
            .map_err(|_| denied("Task clone path is invalid"))?;
        let root_fd = unsafe {
            libc::open(
                root_name.as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_DIRECTORY,
            )
        };
        if root_fd < 0 {
            return Err(denied("Task clone identity changed before Git lookup"));
        }
        let root = unsafe { std::fs::File::from_raw_fd(root_fd) };
        if !workspace_identity::matches_file_identity(&root, &self.root_identity) {
            return Err(denied("Task clone identity changed before Git lookup"));
        }
        let git_name = CString::new(".git").unwrap();
        let git_fd = unsafe {
            libc::openat(
                root.as_raw_fd(),
                git_name.as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_DIRECTORY,
            )
        };
        if git_fd < 0 {
            return Err(denied("Task clone Git metadata identity changed"));
        }
        let mut parent = unsafe { std::fs::File::from_raw_fd(git_fd) };
        if !workspace_identity::matches_file_identity(&parent, &self.git_identity) {
            return Err(denied("Task clone Git metadata identity changed"));
        }
        for component in &components[..components.len() - 1] {
            let name = CString::new(*component)
                .map_err(|_| denied("Task clone Git metadata path is invalid"))?;
            let fd = unsafe {
                libc::openat(
                    parent.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_DIRECTORY,
                )
            };
            if fd < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::NotFound {
                    return Ok(false);
                }
                return Err(denied("Task clone Git reference path is unsafe"));
            }
            parent = unsafe { std::fs::File::from_raw_fd(fd) };
        }
        let name = CString::new(*components.last().unwrap())
            .map_err(|_| denied("Task clone Git metadata path is invalid"))?;
        let mut metadata = std::mem::MaybeUninit::<libc::stat>::uninit();
        let result = unsafe {
            libc::fstatat(
                parent.as_raw_fd(),
                name.as_ptr(),
                metadata.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if result == 0 {
            let metadata = unsafe { metadata.assume_init() };
            if (metadata.st_mode & libc::S_IFMT) != libc::S_IFREG || metadata.st_nlink != 1 {
                return Err(denied("Task clone Git reference is unsafe"));
            }
            return Ok(true);
        }
        if std::io::Error::last_os_error().kind() == std::io::ErrorKind::NotFound {
            return Ok(false);
        }
        Err(denied("Task clone Git reference could not be verified"))
    }

    #[cfg(not(unix))]
    pub(super) fn open_git_file_pinned(
        &self,
        components: &[&str],
    ) -> Result<std::fs::File, ExecutionError> {
        self.revalidate()?;
        let mut path = self.git_metadata.clone();
        for component in components {
            validate_component(component)?;
            path.push(component);
        }
        std::fs::File::open(path).map_err(|_| denied("Task clone Git metadata is unavailable"))
    }

    #[cfg(not(unix))]
    pub(super) fn git_file_exists_pinned(
        &self,
        components: &[&str],
    ) -> Result<bool, ExecutionError> {
        self.revalidate()?;
        let mut path = self.git_metadata.clone();
        for component in components {
            validate_component(component)?;
            path.push(component);
        }
        match std::fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            _ => Err(denied("Task clone Git reference is unsafe")),
        }
    }
}

fn validate_components(components: &[&str]) -> Result<(), ExecutionError> {
    components
        .iter()
        .try_for_each(|component| validate_component(component))
}

fn validate_component(component: &str) -> Result<(), ExecutionError> {
    if component.is_empty() || component.contains('/') || matches!(component, "." | "..") {
        return Err(denied("Task clone Git metadata path is invalid"));
    }
    Ok(())
}
