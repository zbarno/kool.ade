pub(super) fn mask_definitions(code: &mut [u8]) {
    let mut index = 0;
    while let Some(offset) = code[index..]
        .windows(b"macro_rules".len())
        .position(|part| part == b"macro_rules")
    {
        let start = index + offset;
        index = start + b"macro_rules".len();
        if !token_bytes(code, start, b"macro_rules") {
            continue;
        }
        let Some(bang) = skip_trivia(code, index).filter(|at| code.get(*at) == Some(&b'!')) else {
            continue;
        };
        let Some(name) = skip_trivia(code, bang + 1) else {
            continue;
        };
        let name_start = if code[name..].starts_with(b"r#") {
            name + 2
        } else {
            name
        };
        let name_end = identifier_end(code, name_start);
        if name_end == name {
            continue;
        }
        let Some(open) = skip_trivia(code, name_end) else {
            continue;
        };
        let Some((delimiter, close)) = group_delimiters(code[open]) else {
            continue;
        };
        if let Some(end) = super::matching(code, open, delimiter, close) {
            blank(code, start, end + 1);
            index = end + 1;
        } else {
            blank(code, start, code.len());
            break;
        }
    }
    let mut index = 0;
    while let Some(offset) = code[index..]
        .windows(b"macro ".len())
        .position(|part| part == b"macro ")
    {
        let start = index + offset;
        let Some(open_offset) = code[start..].iter().position(|byte| *byte == b'{') else {
            break;
        };
        let open = start + open_offset;
        if let Some(end) = super::matching(code, open, b'{', b'}') {
            blank(code, start, end + 1);
            index = end + 1;
        } else {
            break;
        }
    }
}

pub(super) fn mask_invocations(code: &mut [u8]) {
    mask_invocations_with_assertions(code, true);
}

pub(in super::super) fn mask_all_invocations(code: &mut [u8]) {
    mask_invocations_with_assertions(code, false);
}

fn mask_invocations_with_assertions(code: &mut [u8], preserve_assertions: bool) {
    let mut index = 0;
    let mut work_left = code.len().saturating_mul(8);
    while index < code.len() {
        if code[index] != b'!' {
            index += 1;
            continue;
        }
        let mut name_end = index;
        while name_end > 0 && code[name_end - 1].is_ascii_whitespace() {
            name_end -= 1;
        }
        let mut name_start = name_end;
        while name_start > 0 && identifier_byte(code[name_start - 1]) {
            name_start -= 1;
        }
        if name_start == name_end {
            index += 1;
            continue;
        }
        let mut open = index + 1;
        while open < code.len() && code[open].is_ascii_whitespace() {
            open += 1;
        }
        let Some((&delimiter, close)) = code.get(open).and_then(|delimiter| {
            let close = match delimiter {
                b'(' => b')',
                b'[' => b']',
                b'{' => b'}',
                _ => return None,
            };
            Some((delimiter, close))
        }) else {
            index += 1;
            continue;
        };
        let Some(group_end) = matching_group(code, open, delimiter, close, &mut work_left) else {
            blank(code, index, code.len());
            break;
        };
        let end = group_end + 1;
        let name = &code[name_start..name_end];
        if !preserve_assertions {
            blank(code, name_start, end);
            index = end;
        } else if is_assertion_macro(name) {
            index = open + 1;
        } else if name == b"matches" {
            if let Some(comma) = top_level_comma(code, open + 1, group_end, &mut work_left) {
                blank(code, comma + 1, group_end);
                index = open + 1;
            } else {
                blank(code, name_start, end);
                index = name_start;
            }
        } else {
            blank(code, name_start, end);
            index = name_start;
        }
    }
}

fn skip_trivia(code: &[u8], mut index: usize) -> Option<usize> {
    while code.get(index).is_some_and(u8::is_ascii_whitespace) {
        index += 1;
    }
    (index < code.len()).then_some(index)
}

fn identifier_end(code: &[u8], mut index: usize) -> usize {
    while code
        .get(index)
        .is_some_and(|byte| *byte >= 0x80 || *byte == b'_' || byte.is_ascii_alphanumeric())
    {
        index += 1;
    }
    index
}

fn group_delimiters(byte: u8) -> Option<(u8, u8)> {
    match byte {
        b'(' => Some((b'(', b')')),
        b'[' => Some((b'[', b']')),
        b'{' => Some((b'{', b'}')),
        _ => None,
    }
}

fn token_bytes(code: &[u8], index: usize, value: &[u8]) -> bool {
    code[index..].starts_with(value)
        && (index == 0
            || !code[..index]
                .last()
                .is_some_and(|byte| *byte == b'_' || byte.is_ascii_alphanumeric()))
        && !code[index + value.len()..]
            .first()
            .is_some_and(|byte| *byte == b'_' || byte.is_ascii_alphanumeric())
}

fn identifier_byte(byte: u8) -> bool {
    byte >= 0x80 || byte == b'_' || byte.is_ascii_alphanumeric()
}

fn is_assertion_macro(name: &[u8]) -> bool {
    matches!(
        name,
        b"assert"
            | b"assert_eq"
            | b"assert_ne"
            | b"debug_assert"
            | b"debug_assert_eq"
            | b"debug_assert_ne"
    )
}

fn matching_group(
    bytes: &[u8],
    start: usize,
    open: u8,
    close: u8,
    work_left: &mut usize,
) -> Option<usize> {
    let mut stack = Vec::new();
    for (offset, byte) in bytes.iter().enumerate().skip(start) {
        *work_left = work_left.checked_sub(1)?;
        match byte {
            b'(' | b'[' | b'{' => {
                if stack.len() == 256 {
                    return None;
                }
                stack.push(match byte {
                    b'(' => b')',
                    b'[' => b']',
                    _ => b'}',
                });
            }
            b')' | b']' | b'}' => {
                if stack.pop() != Some(*byte) {
                    return None;
                }
                if stack.is_empty() {
                    return (*byte == close && bytes[start] == open).then_some(offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn top_level_comma(bytes: &[u8], start: usize, end: usize, work_left: &mut usize) -> Option<usize> {
    let mut stack = Vec::new();
    let mut generic_depth = 0usize;
    for (offset, byte) in bytes.iter().enumerate().take(end).skip(start) {
        *work_left = work_left.checked_sub(1)?;
        match byte {
            b'(' | b'[' | b'{' => {
                if stack.len() == 256 {
                    return None;
                }
                stack.push(match byte {
                    b'(' => b')',
                    b'[' => b']',
                    _ => b'}',
                });
            }
            b')' | b']' | b'}' if stack.last() == Some(byte) => {
                stack.pop();
            }
            b'<' if generic_depth > 0 || is_turbofish_start(bytes, offset, start) => {
                generic_depth = generic_depth.checked_add(1)?;
                if generic_depth > 256 {
                    return None;
                }
            }
            b'>' if generic_depth > 0 => generic_depth -= 1,
            b',' if stack.is_empty() && generic_depth == 0 => return Some(offset),
            _ => {}
        }
    }
    None
}

fn is_turbofish_start(bytes: &[u8], angle: usize, lower_bound: usize) -> bool {
    let mut before = angle;
    while before > lower_bound && bytes[before - 1].is_ascii_whitespace() {
        before -= 1;
    }
    before >= lower_bound + 2 && bytes[before - 2..before] == *b"::"
}

fn blank(code: &mut [u8], start: usize, end: usize) {
    for byte in &mut code[start..end] {
        if *byte != b'\n' {
            *byte = b' ';
        }
    }
}
