pub(super) fn section(markdown: &str, title: &str) -> String {
    let mut output = Vec::new();
    let mut active = false;
    for line in markdown.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            if active {
                break;
            }
            active = heading.trim() == title;
            continue;
        }
        if active {
            output.push(line.trim_end());
        }
    }
    output.join("\n").trim().to_owned()
}

pub(crate) fn review_evidence_selector(
    markdown: &str,
) -> Result<Option<super::ReviewEvidenceSelectorV1>, String> {
    use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};

    let mut current_heading = None;
    let mut headings = Vec::new();
    for (event, range) in Parser::new(markdown).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                current_heading = Some((level, String::new(), range.start, range.end));
            }
            Event::Text(text) | Event::Code(text) => {
                if let Some((_, title, _, _)) = &mut current_heading {
                    title.push_str(&text);
                }
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some(mut heading) = current_heading.take() {
                    heading.3 = range.end;
                    headings.push(heading);
                }
            }
            _ => {}
        }
    }
    let matching: Vec<_> = headings
        .iter()
        .enumerate()
        .filter_map(|(index, (level, title, _, _))| {
            (*level == HeadingLevel::H2 && title.trim() == "Review Evidence").then_some(index)
        })
        .collect();
    if matching.is_empty() {
        return Ok(None);
    }
    if matching.len() != 1 {
        return Err("Review Evidence must appear exactly once".into());
    }
    let index = matching[0];
    let body_start = headings[index].3;
    let body_end = headings
        .iter()
        .skip(index + 1)
        .find_map(|(level, _, start, _)| {
            (*level == HeadingLevel::H1 || *level == HeadingLevel::H2).then_some(*start)
        })
        .unwrap_or(markdown.len());
    let body = markdown
        .get(body_start..body_end)
        .ok_or("Review Evidence heading has invalid source offsets")?;
    match body.trim() {
        "sealed-workspace-byte-integrity-v1" => Ok(Some(
            super::ReviewEvidenceSelectorV1::SealedWorkspaceByteIntegrityV1,
        )),
        _ => Err("Review Evidence must name an exact supported selector".into()),
    }
}

pub(super) fn list(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            line.strip_prefix("- ")
                .or_else(|| line.strip_prefix("* "))
                .unwrap_or(line)
                .trim()
                .to_owned()
        })
        .collect()
}

pub(super) fn stable_requirement_id(text: &str) -> String {
    let token = text
        .split(|character: char| character.is_whitespace() || character == ':')
        .next()
        .unwrap_or_default()
        .trim_matches(|character: char| !character.is_ascii_alphanumeric() && character != '-');
    if token.strip_prefix("REQ-").is_some_and(|suffix| {
        !suffix.is_empty()
            && suffix
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '-')
    }) {
        token.to_owned()
    } else {
        format!("REQ-{}", &sha256(text.as_bytes())[..12])
    }
}

pub(super) fn requirement_rationale(text: &str) -> String {
    text.split_once("Rationale:")
        .map(|(_, rationale)| rationale.trim().trim_end_matches('.').to_owned())
        .filter(|rationale| !rationale.is_empty())
        .unwrap_or_else(|| "Not specified in the source specification.".into())
}

pub(super) fn acceptance_criteria_refs(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut ids = Vec::new();
    let mut index = 0;
    while index + 2 < bytes.len() {
        if bytes[index..index + 2].eq_ignore_ascii_case(b"AC") {
            let start = index;
            let mut end = index + 2;
            if end < bytes.len() && bytes[end] == b'-' {
                end += 1;
            }
            let digits = end;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end > digits && (start == 0 || !bytes[start - 1].is_ascii_alphanumeric()) {
                let id = text[start..end].to_ascii_uppercase();
                if !ids.contains(&id) {
                    ids.push(id);
                }
                index = end;
                continue;
            }
        }
        index += 1;
    }
    ids
}

pub(super) fn deferred_assumptions(markdown: &str) -> Vec<String> {
    list(&section(markdown, "Deferred Assumptions"))
}

#[cfg(test)]
#[path = "content_tests.rs"]
mod tests;

pub(super) fn snapshot_uid(feature_uid: &str, content_hash: &str) -> Result<String, String> {
    let feature_uid = uuid::Uuid::parse_str(feature_uid).map_err(|error| error.to_string())?;
    use sha2::Digest as _;
    let digest =
        sha2::Sha256::digest(format!("{}:{content_hash}", feature_uid.hyphenated()).as_bytes());
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(uuid::Uuid::from_bytes(bytes).hyphenated().to_string())
}

pub(super) fn canonical_uuid(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|uuid| uuid.hyphenated().to_string() == value)
}

pub(super) fn is_hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(super) fn sha256(value: &[u8]) -> String {
    use sha2::Digest as _;
    format!("{:x}", sha2::Sha256::digest(value))
}
