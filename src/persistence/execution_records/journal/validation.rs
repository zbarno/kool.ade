#[cfg(unix)]
use sha2::{Digest, Sha256};
use std::path::Path;
#[cfg(unix)]
use std::{fs, io::Read};

/// Hash the exact journal input with bounded scratch storage. The fixed bitset
/// validates contiguous sequence numbers without retaining per-entry paths.
pub(super) fn content_digest(
    root: &Path,
    task: &str,
    execution: &str,
) -> Result<Option<[u8; 32]>, String> {
    #[cfg(not(unix))]
    {
        let _ = (root, task, execution);
        return Ok(None);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let path = super::journal_path(root, task, execution)?;
        let directory = match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => metadata,
            Ok(_) => return Err("execution journal path is not a real directory".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("execution journal path could not be inspected".into()),
        };
        let mut sequences = vec![0_u64; super::MAX_JOURNAL_EVENTS.div_ceil(64)];
        let mut count = 0_usize;
        let mut total_bytes = 0_u64;
        for entry in fs::read_dir(&path).map_err(|_| "execution journal could not be scanned")? {
            let entry = entry.map_err(|_| "execution journal could not be scanned")?;
            let Some((name, metadata)) = super::inspect_journal_entry(&entry)? else {
                continue;
            };
            let sequence = super::parse_event_filename(&name)?;
            if sequence > super::MAX_JOURNAL_EVENTS as u64
                || !metadata.is_file()
                || metadata.file_type().is_symlink()
                || metadata.len() > super::MAX_EVENT_RECORD_BYTES as u64
            {
                return Err("execution journal entry is not a valid regular file".into());
            }
            let index = sequence as usize - 1;
            let mask = 1_u64 << (index % 64);
            if sequences[index / 64] & mask != 0 {
                return Err("execution journal sequence is duplicated".into());
            }
            sequences[index / 64] |= mask;
            count += 1;
            total_bytes = total_bytes
                .checked_add(metadata.len())
                .ok_or_else(|| "execution journal size overflowed".to_owned())?;
        }
        if count > super::MAX_JOURNAL_EVENTS || total_bytes > super::MAX_JOURNAL_BYTES {
            return Err("execution journal exceeds its retention limit".into());
        }
        for sequence in 1..=count {
            let index = sequence - 1;
            if sequences[index / 64] & (1_u64 << (index % 64)) == 0 {
                return Err("execution journal sequence has a gap".into());
            }
        }

        let mut hasher = Sha256::new();
        hasher.update(b"koolade-execution-journal-v1\0");
        let mut buffer = [0_u8; 16 * 1024];
        let mut filename = [0_u8; 25];
        let mut event_path = path.join("00000000000000000001.json");
        #[cfg(test)]
        let mut bytes_read = 0_usize;
        for sequence in 1..=count {
            event_path.set_file_name(event_filename(sequence as u64, &mut filename));
            let mut options = fs::OpenOptions::new();
            options.read(true);
            options.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK);
            let file = options
                .open(&event_path)
                .map_err(|_| "execution journal event could not be read")?;
            let before = file
                .metadata()
                .map_err(|_| "execution journal event could not be read")?;
            if !before.is_file()
                || before.file_type().is_symlink()
                || before.len() > super::MAX_EVENT_RECORD_BYTES as u64
            {
                return Err("execution journal entry is not a regular file".into());
            }
            let verifier = file
                .try_clone()
                .map_err(|_| "execution journal event could not be read")?;
            hasher.update((sequence as u64).to_be_bytes());
            hasher.update(before.len().to_be_bytes());
            let mut read = 0_u64;
            let mut limited = file.take(super::MAX_EVENT_RECORD_BYTES as u64 + 1);
            loop {
                let count = limited
                    .read(&mut buffer)
                    .map_err(|_| "execution journal event could not be read")?;
                if count == 0 {
                    break;
                }
                read += count as u64;
                if read > super::MAX_EVENT_RECORD_BYTES as u64 {
                    return Err("execution journal event exceeds its size limit".into());
                }
                hasher.update(&buffer[..count]);
                #[cfg(test)]
                {
                    bytes_read += count;
                }
            }
            let after = verifier
                .metadata()
                .map_err(|_| "execution journal event could not be read")?;
            if read != before.len() || !same_version(&before, &after) {
                return Ok(None);
            }
        }
        let after_directory = fs::symlink_metadata(&path)
            .map_err(|_| "execution journal path could not be inspected")?;
        if !after_directory.is_dir()
            || after_directory.file_type().is_symlink()
            || !same_version(&directory, &after_directory)
        {
            return Ok(None);
        }
        #[cfg(test)]
        super::super::validation_cache::journal_bytes_read(root, bytes_read);
        Ok(Some(hasher.finalize().into()))
    }
}

#[cfg(unix)]
fn event_filename(sequence: u64, buffer: &mut [u8; 25]) -> &str {
    let mut value = sequence;
    for index in (0..20).rev() {
        buffer[index] = b'0' + (value % 10) as u8;
        value /= 10;
    }
    buffer[20..].copy_from_slice(b".json");
    std::str::from_utf8(buffer).expect("event filename is ASCII")
}

#[cfg(unix)]
fn same_version(before: &std::fs::Metadata, after: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    before.dev() == after.dev()
        && before.ino() == after.ino()
        && before.len() == after.len()
        && before.mtime() == after.mtime()
        && before.mtime_nsec() == after.mtime_nsec()
        && before.ctime() == after.ctime()
        && before.ctime_nsec() == after.ctime_nsec()
}
