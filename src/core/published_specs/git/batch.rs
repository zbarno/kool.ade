use super::{ChildGuard, command, valid_object_id};
use std::{
    io::{BufReader, Read, Write},
    path::Path,
    process::Stdio,
};

pub(in crate::core::published_specs) fn cat_file_batch(
    root: &Path,
    object_ids: &[&str],
    max_object_bytes: usize,
    max_total_bytes: usize,
    spawned: &mut dyn FnMut(),
) -> anyhow::Result<Vec<Vec<u8>>> {
    anyhow::ensure!(object_ids.len() <= 256, "too many published documents");
    for object_id in object_ids {
        anyhow::ensure!(
            valid_object_id(object_id),
            "Git tree has an invalid object ID"
        );
    }
    spawned();
    let child = command(root, &["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut guard = ChildGuard(Some(child));
    let mut input = guard
        .0
        .as_mut()
        .expect("child guard is active")
        .stdin
        .take()
        .ok_or_else(|| anyhow::anyhow!("Git stdin was unavailable"))?;
    let stdout = guard
        .0
        .as_mut()
        .expect("child guard is active")
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("Git stdout was unavailable"))?;
    let mut output = BufReader::new(stdout);
    let mut objects = Vec::with_capacity(object_ids.len());
    let mut total = 0usize;
    for requested in object_ids {
        writeln!(input, "{requested}")?;
        input.flush()?;
        let header = read_header(&mut output)?;
        anyhow::ensure!(
            header
                .iter()
                .all(|byte| byte.is_ascii_graphic() || *byte == b' '),
            "Git returned a malformed cat-file batch header"
        );
        let header = std::str::from_utf8(&header)?;
        let fields = header.split_ascii_whitespace().collect::<Vec<_>>();
        anyhow::ensure!(
            fields.len() == 3 && fields[0] == *requested && fields[1] == "blob",
            "Git returned an invalid cat-file batch header"
        );
        anyhow::ensure!(
            !fields[2].is_empty() && fields[2].bytes().all(|byte| byte.is_ascii_digit()),
            "Git returned an invalid document size"
        );
        let size: usize = fields[2]
            .parse()
            .map_err(|_| anyhow::anyhow!("Git returned an invalid document size"))?;
        anyhow::ensure!(
            size <= max_object_bytes,
            "published document exceeds the {max_object_bytes}-byte limit"
        );
        total = total.saturating_add(size);
        anyhow::ensure!(
            total <= max_total_bytes,
            "published documentation exceeds the aggregate size limit"
        );
        let mut bytes = vec![0; size];
        output.read_exact(&mut bytes)?;
        let mut delimiter = [0; 1];
        output.read_exact(&mut delimiter)?;
        anyhow::ensure!(
            delimiter[0] == b'\n',
            "Git returned a malformed cat-file batch response"
        );
        objects.push(bytes);
    }
    drop(input);
    let mut trailing = [0; 1];
    anyhow::ensure!(
        output.read(&mut trailing)? == 0,
        "Git returned trailing cat-file batch data"
    );
    let status = guard.0.as_mut().expect("child guard is active").wait()?;
    anyhow::ensure!(
        status.success(),
        "Git could not read the published-spec object"
    );
    guard.0.take();
    Ok(objects)
}

fn read_header(reader: &mut impl Read) -> anyhow::Result<Vec<u8>> {
    const MAX_HEADER_BYTES: usize = 128;
    let mut header = Vec::with_capacity(64);
    let mut byte = [0; 1];
    loop {
        anyhow::ensure!(
            header.len() < MAX_HEADER_BYTES,
            "Git returned an oversized cat-file header"
        );
        reader.read_exact(&mut byte)?;
        if byte[0] == b'\n' {
            return Ok(header);
        }
        header.push(byte[0]);
    }
}
