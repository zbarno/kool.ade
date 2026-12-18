use sha2::Digest;

const MAX_LINES: usize = 512;
const MAX_SOURCE: usize = 240;
const MAX_STATEMENT: usize = 512;

pub(super) fn repeated(output: &str) -> Option<[u8; 32]> {
    let lines = output.lines().take(MAX_LINES).collect::<Vec<_>>();
    let mut index = 0;
    while index < lines.len() {
        if let Some(code) = error_code(lines[index]) {
            let end = (index + 1..lines.len())
                .find(|candidate| is_diagnostic_header(lines[*candidate]))
                .unwrap_or(lines.len());
            if let Some(digest) = digest_diagnostic(&lines[index + 1..end], code) {
                return Some(digest);
            }
        }
        index += 1;
    }
    None
}

fn error_code(line: &str) -> Option<&str> {
    let code = line.strip_prefix("error[E")?.split_once("]: ")?.0;
    (code.len() == 4 && code.bytes().all(|byte| byte.is_ascii_digit())).then_some(code)
}

fn is_diagnostic_header(line: &str) -> bool {
    line.starts_with("error:")
        || line.starts_with("error[")
        || line.starts_with("warning:")
        || line.starts_with("warning[")
}

fn digest_diagnostic(lines: &[&str], code: &str) -> Option<[u8; 32]> {
    let (location_index, source, line_number) =
        lines.iter().enumerate().find_map(|(index, line)| {
            let location = line.trim().strip_prefix("-->")?.trim();
            let (source_and_line, column) = location.rsplit_once(':')?;
            column.parse::<u32>().ok().filter(|value| *value > 0)?;
            let (source, line_number) = source_and_line.rsplit_once(':')?;
            let line_number = line_number.parse::<u32>().ok().filter(|value| *value > 0)?;
            (source.starts_with("src/")
                && source.len() <= MAX_SOURCE
                && source.is_ascii()
                && !source.contains([' ', '\t']))
            .then_some((index, source, line_number))
        })?;

    let statement = lines[location_index + 1..]
        .iter()
        .take(32)
        .find_map(|line| {
            let (number, statement) = numbered_source_line(line)?;
            (number == line_number).then_some(statement)
        })?;
    if statement.is_empty() || statement.len() > MAX_STATEMENT || !statement.is_ascii() {
        return None;
    }

    let mut hash = sha2::Sha256::new();
    hash.update(code.as_bytes());
    hash.update([0]);
    hash.update(source.as_bytes());
    hash.update([0]);
    hash.update(statement.as_bytes());
    Some(hash.finalize().into())
}

fn numbered_source_line(line: &str) -> Option<(u32, &str)> {
    let (number, source) = line.trim().split_once('|')?;
    let number = number.trim().parse::<u32>().ok()?;
    Some((number, source.trim()))
}
