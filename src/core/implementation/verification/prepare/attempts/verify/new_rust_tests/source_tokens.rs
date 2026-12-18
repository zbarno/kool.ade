mod test_items;
/// Compares bounded Rust token streams after removing standalone `#[cfg(test)]`
/// modules. Comments and whitespace do not count as source changes. This only
/// establishes a non-test token delta, not a behavioral effect. Inconclusive
/// input fails closed.
#[cfg(test)]
#[path = "source_tokens/tests.rs"]
mod tests;

pub(super) fn has_non_test_token_delta(reviewed: &[u8], current: &[u8]) -> bool {
    let (Ok(reviewed), Ok(current)) = (tokens(reviewed), tokens(current)) else {
        return false;
    };
    if !balanced(&reviewed) || !balanced(&current) {
        return false;
    }
    let (Some(reviewed), Some(current)) = (
        test_items::without_cfg_test_items(reviewed),
        test_items::without_cfg_test_items(current),
    ) else {
        return false;
    };
    reviewed != current
}

fn balanced(tokens: &[String]) -> bool {
    let mut stack = Vec::new();
    for token in tokens {
        match token.as_str() {
            "(" | "[" | "{" => stack.push(token.as_str()),
            ")" if stack.pop() != Some("(") => return false,
            "]" if stack.pop() != Some("[") => return false,
            "}" if stack.pop() != Some("{") => return false,
            _ => {}
        }
    }
    stack.is_empty()
}

const MAX_TOKENS: usize = 200_000;

fn tokens(source: &[u8]) -> Result<Vec<String>, ()> {
    let source = std::str::from_utf8(source).map_err(|_| ())?;
    let bytes = source.as_bytes();
    let mut output = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index].is_ascii_whitespace() {
            index += 1;
            continue;
        }
        if bytes[index..].starts_with(b"//") {
            index += 2;
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if bytes[index..].starts_with(b"/*") {
            index = skip_block_comment(bytes, index)?;
            continue;
        }
        let start = index;
        if let Some(end) = raw_string_end(bytes, index)? {
            index = end;
        } else if bytes[index] == b'\'' && is_lifetime(source, index) {
            index += 1;
        } else if matches!(bytes[index], b'"' | b'\'') {
            index = quoted_end(bytes, index, bytes[index])?;
        } else if is_ident_start(source[index..].chars().next().ok_or(())?) {
            index += source[index..].chars().next().ok_or(())?.len_utf8();
            while index < bytes.len() {
                let character = source[index..].chars().next().ok_or(())?;
                if !is_ident_continue(character) {
                    break;
                }
                index += character.len_utf8();
            }
        } else if bytes[index].is_ascii_digit() {
            index += 1;
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
            {
                index += 1;
            }
            if bytes.get(index) == Some(&b'.')
                && bytes.get(index + 1).is_some_and(u8::is_ascii_digit)
            {
                index += 1;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
                {
                    index += 1;
                }
            }
        } else {
            let character = source[index..].chars().next().ok_or(())?;
            index += if character.is_ascii() {
                punctuation_len(&bytes[index..])
            } else {
                character.len_utf8()
            };
        }
        output.push(source[start..index].to_owned());
        if output.len() > MAX_TOKENS {
            return Err(());
        }
    }
    Ok(output)
}

fn punctuation_len(bytes: &[u8]) -> usize {
    [
        b"<<=".as_slice(),
        b">>=".as_slice(),
        b"...".as_slice(),
        b"..=".as_slice(),
        b"::".as_slice(),
        b"->".as_slice(),
        b"=>".as_slice(),
        b"..".as_slice(),
        b"<<".as_slice(),
        b">>".as_slice(),
        b"==".as_slice(),
        b"!=".as_slice(),
        b"<=".as_slice(),
        b">=".as_slice(),
        b"&&".as_slice(),
        b"||".as_slice(),
        b"+=".as_slice(),
        b"-=".as_slice(),
        b"*=".as_slice(),
        b"/=".as_slice(),
        b"%=".as_slice(),
        b"^=".as_slice(),
        b"&=".as_slice(),
        b"|=".as_slice(),
    ]
    .into_iter()
    .find(|punctuation| bytes.starts_with(punctuation))
    .map_or(1, |punctuation| punctuation.len())
}

fn skip_block_comment(bytes: &[u8], mut index: usize) -> Result<usize, ()> {
    let mut depth = 0usize;
    while index < bytes.len() {
        if bytes[index..].starts_with(b"/*") {
            depth = depth.checked_add(1).ok_or(())?;
            index += 2;
        } else if bytes[index..].starts_with(b"*/") {
            depth = depth.checked_sub(1).ok_or(())?;
            index += 2;
            if depth == 0 {
                return Ok(index);
            }
        } else {
            index += 1;
        }
    }
    Err(())
}

fn raw_string_end(bytes: &[u8], start: usize) -> Result<Option<usize>, ()> {
    let mut quote = start;
    if bytes.get(quote) == Some(&b'b') && bytes.get(quote + 1) == Some(&b'r') {
        quote += 1;
    }
    if bytes.get(quote) != Some(&b'r') {
        return Ok(None);
    }
    let mut cursor = quote + 1;
    while bytes.get(cursor) == Some(&b'#') {
        cursor += 1;
    }
    if bytes.get(cursor) != Some(&b'"') {
        return Ok(None);
    }
    let hashes = cursor - quote - 1;
    cursor += 1;
    while cursor < bytes.len() {
        if bytes[cursor] == b'"'
            && bytes
                .get(cursor + 1..cursor + 1 + hashes)
                .is_some_and(|closing| closing.iter().all(|byte| *byte == b'#'))
        {
            return Ok(Some(cursor + 1 + hashes));
        }
        cursor += 1;
    }
    Err(())
}

fn is_lifetime(source: &str, start: usize) -> bool {
    let mut characters = source[start + 1..].char_indices();
    let Some((_, first)) = characters.next() else {
        return false;
    };
    if !is_ident_start(first) {
        return false;
    }
    let mut end = start + 1 + first.len_utf8();
    for (_, character) in characters {
        if !is_ident_continue(character) {
            break;
        }
        end += character.len_utf8();
    }
    source.as_bytes().get(end) != Some(&b'\'')
}

fn quoted_end(bytes: &[u8], start: usize, quote: u8) -> Result<usize, ()> {
    let mut index = start + 1;
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            index = index.checked_add(2).ok_or(())?;
        } else if bytes[index] == quote {
            return Ok(index + 1);
        } else {
            index += 1;
        }
    }
    Err(())
}

fn is_ident_start(character: char) -> bool {
    character == '_' || character.is_alphabetic()
}

fn is_ident_continue(character: char) -> bool {
    character == '_' || character.is_alphanumeric()
}
