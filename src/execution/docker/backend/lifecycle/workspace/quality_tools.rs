use sha2::Digest;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::{
    fs::{self, OpenOptions},
    io::Read,
    path::Path,
};

use crate::execution::{
    contract::{ExecutionModeV1, ExecutionRequestV1},
    docker::images::{RuntimeProfile, SelectedImage},
    errors::{ExecutionError, ExecutionErrorKind},
};

const OPT_IN: &str = "KOOLADE_RUST_QUALITY_TOOLS_DIR";
const RUST_IMAGE: &str = "sha256:c49256cbe5ea0188bc658a689500d70c41eb51f009a7a7be209caf60a944f3ec";
const RUSTFMT_HASH: &str = "99e625e0640b50d773a0f54b93a7e66a0e89afd5351a4de9a17abe7087c11ac4";
const CARGO_FMT_HASH: &str = "565dd9620e543887d4b955f6985a903a9ef30ef85b9efeac6c233ccf7aee9b6c";
const CARGO_NEXTEST_HASH: &str = "e0db240fb291059e2b07f1b49beb9ebe9d36390c90b1a27e76af77cb231ff66c";
const FILE_LIMIT: u64 = 128 * 1024 * 1024;
const TOTAL_LIMIT: u64 = 256 * 1024 * 1024;
const DESTINATION: &str = "/run/koolade-runtime-qa";

pub(super) struct QualityTools {
    pub archive: Vec<u8>,
}

pub(super) fn load_if_enabled(
    request: &ExecutionRequestV1,
    image: &SelectedImage,
) -> Result<Option<QualityTools>, ExecutionError> {
    if !eligible(request, image) {
        return Ok(None);
    }
    let directory = std::env::var_os(OPT_IN);
    load_from_directory(request, image, directory.as_deref().map(Path::new))
}

fn eligible(request: &ExecutionRequestV1, image: &SelectedImage) -> bool {
    request.mode == ExecutionModeV1::Implementation
        && image.profile == RuntimeProfile::Rust
        && image.digest == RUST_IMAGE
        && image.platform == "linux/amd64"
}

fn load_from_directory(
    request: &ExecutionRequestV1,
    image: &SelectedImage,
    directory: Option<&Path>,
) -> Result<Option<QualityTools>, ExecutionError> {
    if !eligible(request, image) {
        return Ok(None);
    }
    let Some(directory) = directory else {
        return Ok(None);
    };
    if !directory.is_absolute() {
        return Err(invalid_tools());
    }
    let metadata = fs::symlink_metadata(directory).map_err(|_| invalid_tools())?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(invalid_tools());
    }

    let rustfmt = read_pinned(directory, "rustfmt", RUSTFMT_HASH)?;
    let cargo_fmt = read_pinned(directory, "cargo-fmt", CARGO_FMT_HASH)?;
    let cargo_nextest = read_pinned(directory, "cargo-nextest", CARGO_NEXTEST_HASH)?;
    if rustfmt.len() as u64 + cargo_fmt.len() as u64 + cargo_nextest.len() as u64 > TOTAL_LIMIT {
        return Err(invalid_tools());
    }
    Ok(Some(QualityTools {
        archive: archive_tools(&rustfmt, &cargo_fmt, &cargo_nextest)?,
    }))
}

fn read_pinned(
    directory: &Path,
    name: &str,
    expected_hash: &str,
) -> Result<Vec<u8>, ExecutionError> {
    let path = directory.join(name);
    let metadata = fs::symlink_metadata(&path).map_err(|_| invalid_tools())?;
    if !metadata.file_type().is_file() || metadata.len() == 0 || metadata.len() > FILE_LIMIT {
        return Err(invalid_tools());
    }
    let file = open_tool(&path)?;
    let opened_metadata = file.metadata().map_err(|_| invalid_tools())?;
    if !opened_metadata.is_file() {
        return Err(invalid_tools());
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(FILE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid_tools())?;
    if bytes.len() as u64 != metadata.len()
        || bytes.len() as u64 > FILE_LIMIT
        || format!("{:x}", sha2::Sha256::digest(&bytes)) != expected_hash
    {
        return Err(invalid_tools());
    }
    Ok(bytes)
}

#[cfg(unix)]
fn open_tool(path: &Path) -> Result<std::fs::File, ExecutionError> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(|_| invalid_tools())
}

#[cfg(not(unix))]
fn open_tool(path: &Path) -> Result<std::fs::File, ExecutionError> {
    OpenOptions::new()
        .read(true)
        .open(path)
        .map_err(|_| invalid_tools())
}

fn archive_tools(
    rustfmt: &[u8],
    cargo_fmt: &[u8],
    cargo_nextest: &[u8],
) -> Result<Vec<u8>, ExecutionError> {
    use tar::Builder;

    let mut archive = Builder::new(Vec::new());
    append_file(&mut archive, "quality-tools/rustfmt.real", rustfmt)?;
    append_file(&mut archive, "quality-tools/cargo-fmt", cargo_fmt)?;
    append_file(&mut archive, "quality-tools/cargo-nextest", cargo_nextest)?;
    append_file(
        &mut archive,
        "quality-tools/rustfmt",
        b"#!/bin/sh\nexport LD_LIBRARY_PATH=/usr/local/rustup/toolchains/1.98.1-x86_64-unknown-linux-gnu/lib\nexec /run/koolade-runtime-qa/quality-tools/rustfmt.real \"$@\"\n",
    )?;
    archive.finish().map_err(|_| invalid_tools())?;
    archive.into_inner().map_err(|_| invalid_tools())
}

fn append_file<W: std::io::Write>(
    archive: &mut tar::Builder<W>,
    name: &str,
    bytes: &[u8],
) -> Result<(), ExecutionError> {
    use tar::{EntryType, Header};

    let mut header = Header::new_gnu();
    header.set_entry_type(EntryType::Regular);
    header.set_size(bytes.len() as u64);
    header.set_mode(0o755);
    header.set_uid(10001);
    header.set_gid(10001);
    header.set_cksum();
    archive
        .append_data(&mut header, name, bytes)
        .map_err(|_| invalid_tools())
}

pub(super) fn destination() -> &'static str {
    DESTINATION
}

fn invalid_tools() -> ExecutionError {
    ExecutionError::new(
        ExecutionErrorKind::PolicyDenied,
        "Operator-provided Rust quality tools failed pinned validation or staging",
        false,
    )
}

#[cfg(test)]
#[path = "quality_tools/tests.rs"]
mod tests;
