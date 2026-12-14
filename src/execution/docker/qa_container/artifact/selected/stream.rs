use std::{
    fs::File,
    io::{self, Read},
};

use sha2::{Digest, Sha256};

use crate::execution::errors::ExecutionError;

pub(super) struct VerifiedInput {
    pub path: String,
    pub file: File,
    pub opened_len: u64,
    pub expected_hash: String,
    pub executable: bool,
    pub is_elf: bool,
}

pub(super) fn append_file<W: io::Write>(
    tar: &mut tar::Builder<W>,
    mut input: VerifiedInput,
    aggregate: &mut Sha256,
    denied: &impl Fn(&'static str) -> ExecutionError,
) -> Result<(), ExecutionError> {
    aggregate.update(input.path.as_bytes());
    aggregate.update([0]);
    let mut file_hash = Sha256::new();
    let mut reader = HashingReader {
        file: &mut input.file,
        file_hash: &mut file_hash,
        aggregate,
        remaining: input.opened_len,
        size: 0,
        prefix: [0; 4],
    };
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Regular);
    header.set_size(input.opened_len);
    header.set_mode(if input.executable { 0o555 } else { 0o444 });
    header.set_cksum();
    tar.append_data(&mut header, &input.path, &mut reader)
        .map_err(|_| denied("Runtime QA artifact snapshot cannot be encoded"))?;
    let complete = reader.remaining == 0
        && reader.size == input.opened_len
        && (!input.is_elf || reader.prefix == *b"\x7fELF");

    let mut extra = [0u8; 1];
    let extra_bytes = input
        .file
        .read(&mut extra)
        .map_err(|_| denied("Approved runtime QA artifact cannot be captured"))?;
    let after = input
        .file
        .metadata()
        .map_err(|_| denied("Approved runtime QA artifact metadata is unavailable"))?;
    let actual_hash = format!("{:x}", file_hash.finalize());
    if !complete
        || extra_bytes != 0
        || !after.is_file()
        || after.len() != input.opened_len
        || actual_hash != input.expected_hash
    {
        return Err(denied(
            "Runtime QA artifact does not match its build receipt",
        ));
    }
    Ok(())
}

struct HashingReader<'a> {
    file: &'a mut File,
    file_hash: &'a mut Sha256,
    aggregate: &'a mut Sha256,
    remaining: u64,
    size: u64,
    prefix: [u8; 4],
}

impl Read for HashingReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.remaining == 0 || buffer.is_empty() {
            return Ok(0);
        }
        let limit = buffer.len().min(self.remaining as usize);
        let count = self.file.read(&mut buffer[..limit])?;
        let prefix_start = self.size as usize;
        if prefix_start < self.prefix.len() {
            let prefix_count = count.min(self.prefix.len() - prefix_start);
            self.prefix[prefix_start..prefix_start + prefix_count]
                .copy_from_slice(&buffer[..prefix_count]);
        }
        self.remaining -= count as u64;
        self.size += count as u64;
        self.file_hash.update(&buffer[..count]);
        self.aggregate.update(&buffer[..count]);
        Ok(count)
    }
}
