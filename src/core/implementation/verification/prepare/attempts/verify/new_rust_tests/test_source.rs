pub(super) fn has_test_function(source: &str, name: &str) -> bool {
    let code = mask_comments_and_literals(source);
    let needle = "fn ";
    for (function, _) in code.match_indices(needle) {
        let name_start = function + needle.len();
        if !code[name_start..].starts_with(name) {
            continue;
        }
        let after_name = name_start + name.len();
        if code[after_name..]
            .chars()
            .next()
            .is_some_and(|character| character == '_' || character.is_ascii_alphanumeric())
            || inside_macro_definition(&code, function)
        {
            continue;
        }
        if has_test_attribute(&code, function, after_name) {
            return true;
        }
    }
    false
}

fn has_test_attribute(code: &str, function: usize, after_name: usize) -> bool {
    let prefix = &code[..function];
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
    let Some((attribute, marker)) = test_attribute else {
        return false;
    };
    let attribute_prefix = &prefix[attribute..];
    if attribute_prefix.contains("fn ") || !attribute_prefix.starts_with(marker) {
        return false;
    }
    let attributes = &code[attribute..function];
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
        return false;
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
            return false;
        }
    }
    let declaration = &code[after_name..];
    let Some(open_paren) = declaration.find('(') else {
        return false;
    };
    let Some(close_paren) = declaration[open_paren..].find(')') else {
        return false;
    };
    let signature_tail = &declaration[open_paren + close_paren + 1..];
    let Some(body_start) = signature_tail.find('{') else {
        return false;
    };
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
    let Some(body_end) = body_end else {
        return false;
    };
    body[1..body_end]
        .chars()
        .any(|character| character.is_ascii_alphanumeric() || character == '_')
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
