#[derive(Debug, PartialEq, Eq)]
pub(in super::super) struct Evidence {
    pub(in super::super) missing_calls: Vec<String>,
    pub(in super::super) has_assertion: bool,
}

pub(super) fn declaration_source(source: &str) -> String {
    let mut code = super::mask_comments_and_literals(source).into_bytes();
    macros::mask_definitions(&mut code);
    macros::mask_all_invocations(&mut code);
    String::from_utf8(code).expect("space masking preserves valid UTF-8")
}

/// Checks call-shaped syntax in one test body; it does not prove execution,
/// control flow, or that an assertion is semantically useful.
pub(in super::super) fn inspect_source(
    source: &str,
    name: &str,
    required: &[String],
) -> Option<Evidence> {
    let code = super::mask_comments_and_literals(source);
    let declarations = declaration_source(source);
    let mut evidence = None;
    for (function, _) in declarations.match_indices("fn") {
        if !super::keyword_at(&declarations, function, "fn") {
            continue;
        }
        let Some((declared_name, after_name)) = super::function_name(&declarations, function)
        else {
            continue;
        };
        if declared_name == name
            && !super::inside_macro_definition(&declarations, function)
            && let Some(body) = super::test_body(&declarations, &code, function, after_name)
        {
            if evidence.is_some() {
                return None;
            }
            evidence = Some(inspect(body, required));
        }
    }
    evidence
}

pub(super) fn inspect(body: &str, required: &[String]) -> Evidence {
    let mut code = body.as_bytes().to_vec();
    mask_attributes(&mut code);
    mask_nested_functions(&mut code);
    macros::mask_definitions(&mut code);
    macros::mask_invocations(&mut code);
    let code = String::from_utf8(code).expect("space masking preserves valid UTF-8");
    let mut scan_budget = code.len().saturating_mul(16);
    let missing_calls = required
        .iter()
        .filter(|name| !has_direct_call(&code, name, &mut scan_budget))
        .cloned()
        .collect();
    Evidence {
        missing_calls,
        has_assertion: [
            "assert",
            "assert_eq",
            "assert_ne",
            "debug_assert",
            "debug_assert_eq",
            "debug_assert_ne",
        ]
        .iter()
        .any(|name| has_macro_call(&code, name)),
    }
}

fn has_direct_call(code: &str, name: &str, scan_budget: &mut usize) -> bool {
    if consume_scan_budget(scan_budget, code.len()).is_none() {
        return false;
    }
    code.match_indices(name).any(|(index, _)| {
        let before = code[..index].chars().next_back();
        let after = &code[index + name.len()..];
        identifier_boundary(before)
            && after
                .chars()
                .next()
                .is_none_or(|character| !identifier_character(character))
            && is_call_arguments(after, scan_budget)
    })
}

fn is_call_arguments(after_name: &str, scan_budget: &mut usize) -> bool {
    let Some(after_name) = trim_start_with_budget(after_name, scan_budget) else {
        return false;
    };
    if after_name.starts_with('(') {
        return true;
    }
    let Some(generics) = after_name.strip_prefix("::") else {
        return false;
    };
    let Some(generics) = trim_start_with_budget(generics, scan_budget) else {
        return false;
    };
    if !generics.starts_with('<') {
        return false;
    }
    let mut depth = 0usize;
    for (index, character) in generics.char_indices() {
        if consume_scan_budget(scan_budget, character.len_utf8()).is_none() {
            return false;
        }
        match character {
            '<' => {
                depth += 1;
                if depth > 256 {
                    return false;
                }
            }
            '>' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let suffix = &generics[index + 1..];
                    return trim_start_with_budget(suffix, scan_budget)
                        .is_some_and(|trimmed_suffix| trimmed_suffix.starts_with('('));
                }
            }
            _ => {}
        }
    }
    false
}

fn trim_start_with_budget<'a>(value: &'a str, scan_budget: &mut usize) -> Option<&'a str> {
    for (index, character) in value.char_indices() {
        consume_scan_budget(scan_budget, character.len_utf8())?;
        if !character.is_whitespace() {
            return Some(&value[index..]);
        }
    }
    Some(&value[value.len()..])
}

fn consume_scan_budget(budget: &mut usize, amount: usize) -> Option<()> {
    *budget = budget.checked_sub(amount)?;
    Some(())
}

fn has_macro_call(code: &str, name: &str) -> bool {
    code.match_indices(name).any(|(index, _)| {
        let before = code[..index].chars().next_back();
        let after = &code[index + name.len()..];
        identifier_boundary(before)
            && after
                .chars()
                .next()
                .is_none_or(|character| !identifier_character(character))
            && macro_delimiter_after_bang(after)
    })
}

fn macro_delimiter_after_bang(after_name: &str) -> bool {
    let Some(after_bang) = after_name.trim_start().strip_prefix('!') else {
        return false;
    };
    matches!(
        after_bang.trim_start().as_bytes().first(),
        Some(b'(' | b'[' | b'{')
    )
}

fn identifier_boundary(character: Option<char>) -> bool {
    character.is_none_or(|character| !identifier_character(character))
}

fn identifier_character(character: char) -> bool {
    character == '_' || character.is_alphanumeric()
}

fn mask_attributes(bytes: &mut [u8]) {
    let mut index = 0;
    while index + 1 < bytes.len() {
        if bytes[index] == b'#' && bytes[index + 1] == b'[' {
            let Some(end) = matching(bytes, index + 1, b'[', b']') else {
                blank(bytes, index, bytes.len());
                break;
            };
            blank(bytes, index, end + 1);
            index = end + 1;
            continue;
        }
        index += 1;
    }
}

fn mask_nested_functions(code: &mut [u8]) {
    let mut index = 0;
    while index < code.len() {
        let Some(offset) = code[index..].windows(2).position(|pair| pair == b"fn") else {
            break;
        };
        let start = index + offset;
        if !keyword_bytes(code, start, b"fn") {
            index = start + 2;
            continue;
        }
        if let Some(end) = function_item_end(code, start + 2) {
            blank(code, start, end);
            index = start;
        } else {
            blank(code, start, code.len());
            break;
        }
    }
}

fn function_item_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut index = start;
    let mut parens = 0usize;
    let mut brackets = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'(' => parens += 1,
            b')' => parens = parens.checked_sub(1)?,
            b'[' => brackets += 1,
            b']' => brackets = brackets.checked_sub(1)?,
            b'{' if parens == 0 && brackets == 0 => {
                return matching(bytes, index, b'{', b'}').map(|end| end + 1);
            }
            b';' if parens == 0 && brackets == 0 => return Some(index + 1),
            _ => {}
        }
        index += 1;
    }
    None
}

fn matching(bytes: &[u8], start: usize, open: u8, close: u8) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in bytes.iter().enumerate().skip(start) {
        if *byte == open {
            depth += 1;
            if depth > 256 {
                return None;
            }
        } else if *byte == close {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(offset);
            }
        }
    }
    None
}

fn keyword_bytes(code: &[u8], index: usize, value: &[u8]) -> bool {
    code[index..].starts_with(value)
        && (index == 0
            || !code[..index]
                .last()
                .is_some_and(|byte| *byte == b'_' || byte.is_ascii_alphanumeric()))
        && code[index + value.len()..]
            .first()
            .is_some_and(u8::is_ascii_whitespace)
}

fn blank(code: &mut [u8], start: usize, end: usize) {
    for byte in &mut code[start..end] {
        if *byte != b'\n' {
            *byte = b' ';
        }
    }
}

mod macros;
#[cfg(test)]
#[path = "required_calls/tests.rs"]
mod tests;
