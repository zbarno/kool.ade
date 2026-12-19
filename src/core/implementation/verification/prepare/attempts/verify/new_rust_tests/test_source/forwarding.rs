use super::*;

pub(super) fn is_direct_forwarder(
    declarations: &str,
    code: &str,
    candidate: usize,
    body: &str,
) -> bool {
    let Some(callee) = direct_call(body) else {
        return false;
    };
    let tokens = tokens(declarations);
    let candidate_module = module_scope_at_candidate(declarations, candidate);
    let mut braces = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match token.text {
            "{" => push_brace(&mut braces, token.start, is_module_open(&tokens, index)),
            "}" => {
                braces.pop();
            }
            "fn" if tokens
                .get(index + 1)
                .is_some_and(|next| is_identifier(next.text)) =>
            {
                if token.start == candidate {
                    continue;
                }
                let function_name = tokens[index + 1];
                if function_name.text != callee
                    || module_scope(&braces) != candidate_module
                    || inside_macro_definition(declarations, token.start)
                {
                    continue;
                }
                if test_body(declarations, code, token.start, function_name.end).is_some() {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

#[derive(Clone, Copy)]
struct Token<'a> {
    start: usize,
    end: usize,
    text: &'a str,
}

fn tokens(code: &str) -> Vec<Token<'_>> {
    let mut output = Vec::new();
    let mut chars = code.char_indices().peekable();
    while let Some((start, character)) = chars.next() {
        if character.is_whitespace() {
            continue;
        }
        let end = if character == '_' || character.is_alphabetic() {
            let mut end = start + character.len_utf8();
            while let Some(&(index, next)) = chars.peek() {
                if next == '_' || next.is_alphanumeric() {
                    chars.next();
                    end = index + next.len_utf8();
                } else {
                    break;
                }
            }
            end
        } else {
            start + character.len_utf8()
        };
        output.push(Token {
            start,
            end,
            text: &code[start..end],
        });
    }
    output
}

fn is_identifier(value: &str) -> bool {
    let mut characters = value.chars();
    characters
        .next()
        .is_some_and(|first| first == '_' || first.is_alphabetic())
        && characters.all(|character| character == '_' || character.is_alphanumeric())
}

fn is_module_open(tokens: &[Token<'_>], open: usize) -> bool {
    let Some(name) = open.checked_sub(1).and_then(|index| tokens.get(index)) else {
        return false;
    };
    if !is_identifier(name.text) {
        return false;
    }
    let Some(previous) = open.checked_sub(2).and_then(|index| tokens.get(index)) else {
        return false;
    };
    if previous.text == "mod" {
        return true;
    }
    open >= 4
        && previous.text == "#"
        && tokens[open - 3].text == "r"
        && tokens[open - 4].text == "mod"
}

fn push_brace(braces: &mut Vec<(usize, Option<usize>)>, index: usize, is_module: bool) {
    let scope = if is_module {
        Some(index)
    } else {
        module_scope(braces)
    };
    braces.push((index, scope));
}

fn module_scope(braces: &[(usize, Option<usize>)]) -> Option<usize> {
    braces.last().and_then(|(_, scope)| *scope)
}

fn module_scope_at_candidate(code: &str, target: usize) -> Option<usize> {
    let tokens = tokens(&code[..target]);
    let mut braces = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match token.text {
            "{" => push_brace(&mut braces, token.start, is_module_open(&tokens, index)),
            "}" => {
                braces.pop();
            }
            _ => {}
        }
    }
    module_scope(&braces)
}

fn direct_call(body: &str) -> Option<&str> {
    let body = body.trim();
    let body = body.strip_suffix(';').unwrap_or(body).trim();
    let open = body.find('(')?;
    if body.get(open + 1..)?.trim() != ")" {
        return None;
    }
    let name = body[..open].trim();
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte == b'_' || byte.is_ascii_alphanumeric())
        || (!name.as_bytes()[0].is_ascii_alphabetic() && name.as_bytes()[0] != b'_')
    {
        return None;
    }
    Some(name)
}
