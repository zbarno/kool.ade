use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use crate::execution::errors::ExecutionError;

use super::denied;

const MAX_PACK_BYTES: u64 = 256 * 1024 * 1024;
const MAX_OBJECT_LIST_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ADDRESS_SPACE_BYTES: u64 = 1024 * 1024 * 1024;
const GIT_TIMEOUT: Duration = Duration::from_secs(20);

pub(super) fn pack_objects(
    execution_root: &Path,
    source_git: &Path,
    object_ids: &[String],
    pack_file: File,
    deadline: Instant,
) -> Result<(), ExecutionError> {
    let object_list_path = execution_root.join("pack-object-list");
    let mut object_list = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(&object_list_path)
        .map_err(|_| denied("Git inspection staging is unavailable"))?;
    let list_write = (|| {
        let mut written = 0_u64;
        for object in object_ids {
            let line_bytes = object.len() as u64 + 1;
            written = written
                .checked_add(line_bytes)
                .filter(|size| *size <= MAX_OBJECT_LIST_BYTES)
                .ok_or_else(|| denied("Git inspection object list exceeds the staging limit"))?;
            object_list
                .write_all(object.as_bytes())
                .and_then(|()| object_list.write_all(b"\n"))
                .map_err(|_| denied("Git inspection staging is unavailable"))?;
        }
        Ok(())
    })();
    drop(object_list);
    if let Err(error) = list_write {
        let _ = fs::remove_file(&object_list_path);
        return Err(error);
    }
    let object_list_file = File::open(&object_list_path)
        .map_err(|_| denied("Git inspection staging is unavailable"))?;
    let mut command = git_command(source_git);
    command
        .args(["pack-objects", "--threads=1", "--stdout"])
        .stdin(Stdio::from(object_list_file))
        .stdout(Stdio::from(pack_file))
        .stderr(Stdio::null());
    set_process_limits(&mut command, MAX_PACK_BYTES);
    let result = command
        .spawn()
        .map_err(|_| denied("Git inspection history could not be packed"))
        .and_then(|mut child| {
            if wait_until(&mut child, deadline)? {
                Ok(())
            } else {
                Err(denied("Git inspection history could not be packed"))
            }
        });
    let _ = fs::remove_file(object_list_path);
    result
}

pub(super) fn index_pack(
    git: &Path,
    incoming: &Path,
    deadline: Instant,
) -> Result<(), ExecutionError> {
    let input = File::open(incoming).map_err(|_| denied("Git inspection pack is unavailable"))?;
    let mut command = git_command(git);
    command
        .args(["index-pack", "--threads=1", "--stdin", "--strict"])
        .stdin(Stdio::from(input))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    set_process_limits(&mut command, MAX_PACK_BYTES);
    let mut child = command
        .spawn()
        .map_err(|_| denied("Git inspection history could not be indexed"))?;
    if !wait_until(&mut child, deadline)? {
        return Err(denied("Git inspection history is malformed or timed out"));
    }
    Ok(())
}

pub(super) fn validate_snapshot_index(git: &Path) -> Result<(), ExecutionError> {
    let mut command = git_command(git);
    command
        .args(["ls-files", "--stage"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    set_process_limits(&mut command, MAX_OBJECT_LIST_BYTES);
    let mut child = command
        .spawn()
        .map_err(|_| denied("Git inspection index is malformed"))?;
    if !wait_bounded(&mut child)? {
        return Err(denied("Git inspection index is malformed"));
    }
    Ok(())
}

pub(super) fn git_command(git_dir: &Path) -> Command {
    let executable = if Path::new("/usr/bin/git").is_file() {
        "/usr/bin/git"
    } else {
        "/bin/git"
    };
    let mut command = Command::new(executable);
    command
        .current_dir(git_dir)
        .arg("--git-dir=.")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", "/nonexistent")
        .env("GIT_WORK_TREE", ".")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0");
    command
}

pub(super) fn wait_bounded(child: &mut Child) -> Result<bool, ExecutionError> {
    wait_until(child, deadline())
}

pub(super) fn deadline() -> Instant {
    Instant::now() + GIT_TIMEOUT
}

fn wait_until(child: &mut Child, deadline: Instant) -> Result<bool, ExecutionError> {
    loop {
        if Instant::now() >= deadline {
            stop_child(child);
            return Err(denied("Git inspection process timed out"));
        }
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status.success()),
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(_) => {
                stop_child(child);
                return Err(denied("Git inspection process could not be observed"));
            }
        }
    }
}

pub(super) fn set_process_limits(command: &mut Command, maximum_file_bytes: u64) {
    use std::os::unix::process::CommandExt;
    unsafe {
        command.pre_exec(move || {
            let file_limit = libc::rlimit {
                rlim_cur: maximum_file_bytes as libc::rlim_t,
                rlim_max: maximum_file_bytes as libc::rlim_t,
            };
            if libc::setrlimit(libc::RLIMIT_FSIZE, &file_limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            let memory_limit = libc::rlimit {
                rlim_cur: MAX_ADDRESS_SPACE_BYTES as libc::rlim_t,
                rlim_max: MAX_ADDRESS_SPACE_BYTES as libc::rlim_t,
            };
            #[cfg(any(target_os = "linux", target_os = "android"))]
            let memory_resource = libc::RLIMIT_AS;
            #[cfg(not(any(target_os = "linux", target_os = "android")))]
            let memory_resource = libc::RLIMIT_DATA;
            if libc::setrlimit(memory_resource, &memory_limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

fn stop_child(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}
