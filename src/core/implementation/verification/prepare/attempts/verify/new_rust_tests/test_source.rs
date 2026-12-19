mod forwarding;
pub(super) mod required_calls;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TestFunctionEvidence {
    Missing,
    Substantive,
    DirectTestForwarder,
}

pub(super) fn test_function_evidence(source: &str, name: &str) -> TestFunctionEvidence {
    let code = mask_comments_and_literals(source);
    let declarations = required_calls::declaration_source(source);
    for (function, _) in declarations.match_indices("fn") {
        if !keyword_at(&declarations, function, "fn") {
            continue;
        }
        let Some((declared_name, after_name)) = function_name(&declarations, function) else {
            continue;
        };
        if declared_name != name || inside_macro_definition(&declarations, function) {
            continue;
        }
        if let Some(body) = test_body(&declarations, &code, function, after_name) {
            if !body
                .chars()
                .any(|character| character.is_ascii_alphanumeric() || character == '_')
            {
                continue;
            }
            if forwarding::is_direct_forwarder(&declarations, &code, function, body) {
                return TestFunctionEvidence::DirectTestForwarder;
            }
            return TestFunctionEvidence::Substantive;
        }
    }
    TestFunctionEvidence::Missing
}

pub(super) fn has_test_function_declaration(source: &str, name: &str) -> bool {
    let code = mask_comments_and_literals(source);
    let declarations = required_calls::declaration_source(source);
    for (function, _) in declarations.match_indices("fn") {
        if !keyword_at(&declarations, function, "fn") {
            continue;
        }
        let Some((declared_name, after_name)) = function_name(&declarations, function) else {
            continue;
        };
        if declared_name == name
            && !inside_macro_definition(&declarations, function)
            && test_body(&declarations, &code, function, after_name).is_some()
        {
            return true;
        }
    }
    false
}

fn keyword_at(code: &str, index: usize, keyword: &str) -> bool {
    code[index..].starts_with(keyword)
        && (index == 0
            || !code[..index]
                .chars()
                .next_back()
                .is_some_and(|character| character == '_' || character.is_alphanumeric()))
        && code[index + keyword.len()..]
            .chars()
            .next()
            .is_some_and(char::is_whitespace)
}

fn function_name(code: &str, function: usize) -> Option<(&str, usize)> {
    let declaration = &code[function + 2..];
    let name_offset = declaration.len() - declaration.trim_start().len();
    let declaration = &declaration[name_offset..];
    let name_end = declaration
        .char_indices()
        .find(|(_, character)| !(*character == '_' || character.is_alphanumeric()))
        .map_or(declaration.len(), |(index, _)| index);
    (name_end > 0).then(|| {
        let name_start = function + 2 + name_offset;
        (
            &code[name_start..name_start + name_end],
            name_start + name_end,
        )
    })
}

fn test_body<'a>(
    declarations: &str,
    code: &'a str,
    function: usize,
    after_name: usize,
) -> Option<&'a str> {
    let prefix = &declarations[..function];
    let test_attribute = prefix
        .rfind("#[test]")
        .map(|index| (index, "#[test]"))
        .into_iter()
        .chain(
            prefix
                .rfind("#[tokio::test")
                .map(|index| (index, "#[tokio::test")),
        )
        .max_by_key(|(index, _)| *index);
    let (attribute, marker) = test_attribute?;
    let attribute_prefix = &prefix[attribute..];
    if attribute_prefix
        .match_indices("fn")
        .any(|(index, _)| keyword_at(attribute_prefix, index, "fn"))
        || !attribute_prefix.starts_with(marker)
    {
        return None;
    }
    let attributes = &declarations[attribute..function];
    let preceding_attributes = prefix
        .lines()
        .rev()
        .take_while(|line| {
            let trimmed = line.trim();
            trimmed.is_empty() || trimmed.starts_with("#[")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let attributes = format!("{preceding_attributes}\n{attributes}");
    if attributes.contains("#[ignore")
        || attributes.contains("#[cfg(any())]")
        || attributes.contains("#[cfg(FALSE)]")
    {
        return None;
    }
    if marker == "#[tokio::test" {
        let test_attribute = attributes
            .split("#[tokio::test")
            .nth(1)
            .and_then(|value| value.split(']').next())
            .unwrap_or_default();
        if test_attribute
            .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
            .any(|part| part == "ignore")
        {
            return None;
        }
    }
    let declaration = &code[after_name..];
    let open_paren = declaration.find('(')?;
    let close_paren = declaration[open_paren..].find(')')?;
    let signature_tail = &declaration[open_paren + close_paren + 1..];
    let body_start = signature_tail.find('{')?;
    let body = &signature_tail[body_start..];
    let mut depth = 0usize;
    let mut body_end = None;
    for (index, character) in body.char_indices() {
        if character == '{' {
            depth += 1;
        } else if character == '}' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                body_end = Some(index);
                break;
            }
        }
    }
    let body_end = body_end?;
    let contents = &body[1..body_end];
    Some(contents)
}

fn inside_macro_definition(code: &str, function: usize) -> bool {
    ["macro_rules!", "macro "]
        .into_iter()
        .flat_map(|marker| code.match_indices(marker).map(|(index, _)| index))
        .any(|start| {
            if start >= function {
                return false;
            }
            let Some(open) = code[start..].find('{').map(|offset| start + offset) else {
                return false;
            };
            let mut depth = 0usize;
            for (offset, character) in code[open..].char_indices() {
                if character == '{' {
                    depth += 1;
                } else if character == '}' {
                    depth -= 1;
                    if depth == 0 {
                        return function < open + offset;
                    }
                }
            }
            true
        })
}

fn mask_comments_and_literals(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut output = bytes.to_vec();
    let mut index = 0;
    while index < bytes.len() {
        let end = if bytes[index..].starts_with(b"//") {
            bytes[index..]
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(bytes.len(), |offset| index + offset)
        } else if bytes[index..].starts_with(b"/*") {
            block_comment_end(bytes, index)
        } else if bytes[index] == b'"' {
            quoted_end(bytes, index, b'"')
        } else if bytes[index] == b'\'' && looks_like_char_literal(bytes, index) {
            quoted_end(bytes, index, b'\'')
        } else if bytes[index] == b'r' {
            raw_string_end(bytes, index).unwrap_or(index)
        } else {
            index
        };
        if end > index {
            for byte in &mut output[index..end] {
                if *byte != b'\n' {
                    *byte = b' ';
                }
            }
            index = end;
        } else {
            index += 1;
        }
    }
    String::from_utf8_lossy(&output).into_owned()
}

fn block_comment_end(bytes: &[u8], start: usize) -> usize {
    let mut depth = 1usize;
    let mut index = start + 2;
    while index + 1 < bytes.len() {
        if bytes[index..].starts_with(b"/*") {
            depth += 1;
            index += 2;
        } else if bytes[index..].starts_with(b"*/") {
            depth -= 1;
            index += 2;
            if depth == 0 {
                return index;
            }
        } else {
            index += 1;
        }
    }
    bytes.len()
}

fn quoted_end(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut index = start + 1;
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            index = (index + 2).min(bytes.len());
        } else if bytes[index] == quote {
            return index + 1;
        } else {
            index += 1;
        }
    }
    bytes.len()
}

fn looks_like_char_literal(bytes: &[u8], start: usize) -> bool {
    bytes[start + 1..].iter().take(8).any(|byte| *byte == b'\'')
}

fn raw_string_end(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start + 1) == Some(&b'"') {
        return Some(quoted_end(bytes, start + 1, b'"'));
    }
    if bytes.get(start + 1) != Some(&b'#') {
        return None;
    }
    let hashes = bytes[start + 1..]
        .iter()
        .take_while(|byte| **byte == b'#')
        .count();
    let quote = start + 1 + hashes;
    if bytes.get(quote) != Some(&b'"') {
        return None;
    }
    let mut index = quote + 1;
    while index < bytes.len() {
        if bytes[index] == b'"'
            && bytes
                .get(index + 1..index + 1 + hashes)
                .is_some_and(|suffix| suffix.iter().all(|byte| *byte == b'#'))
        {
            return Some(index + 1 + hashes);
        }
        index += 1;
    }
    Some(bytes.len())
}
