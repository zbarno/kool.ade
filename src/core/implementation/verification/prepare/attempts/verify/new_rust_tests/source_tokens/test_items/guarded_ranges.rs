use super::{guarded_calls, matching_delimiter};

const MAX_MACRO_ITEM_TOKENS: usize = 16_384;

pub(super) fn semicolon_end(tokens: &[String], start: usize) -> Option<usize> {
    let mut index = start;
    while index < tokens.len() {
        match tokens[index].as_str() {
            "(" => index = matching_delimiter(tokens, index, "(", ")")? + 1,
            "[" => index = matching_delimiter(tokens, index, "[", "]")? + 1,
            "{" => index = matching_delimiter(tokens, index, "{", "}")? + 1,
            ";" => return Some(index + 1),
            _ => index += 1,
        }
    }
    None
}

pub(super) fn if_expression_end(tokens: &[String], start: usize) -> Option<usize> {
    const MAX_ELSE_IF_CHAIN: usize = 128;

    let mut if_start = start;
    for _ in 0..MAX_ELSE_IF_CHAIN {
        let body = if_body_open(tokens, if_start)?;
        let mut end = matching_delimiter(tokens, body, "{", "}")? + 1;
        if tokens.get(end).map(String::as_str) != Some("else") {
            if tokens.get(end).map(String::as_str) == Some(";") {
                return Some(end + 1);
            }
            return expression_boundary(tokens, end).then_some(end);
        }
        end += 1;
        if tokens.get(end).map(String::as_str) == Some("if") {
            if_start = end;
            continue;
        }
        if tokens.get(end).map(String::as_str) == Some("{") {
            end = matching_delimiter(tokens, end, "{", "}")? + 1;
            if tokens.get(end).map(String::as_str) == Some(";") {
                return Some(end + 1);
            }
            return expression_boundary(tokens, end).then_some(end);
        }
        return None;
    }
    None
}

fn if_body_open(tokens: &[String], start: usize) -> Option<usize> {
    let mut index = start + 1;
    while index < tokens.len() {
        match tokens[index].as_str() {
            "(" => index = matching_delimiter(tokens, index, "(", ")")? + 1,
            "[" => index = matching_delimiter(tokens, index, "[", "]")? + 1,
            "{" => {
                let close = matching_delimiter(tokens, index, "{", "}")?;
                // A struct pattern in `if let Pattern { fields } = value { ... }`
                // ends before the equality; the following brace is the body.
                if tokens.get(close + 1).map(String::as_str) == Some("=") {
                    index = close + 2;
                } else {
                    return Some(index);
                }
            }
            _ => index += 1,
        }
    }
    None
}

pub(super) fn macro_item_end(tokens: &[String], start: usize) -> Option<usize> {
    let mut index = start;
    if !tokens.get(index).is_some_and(|token| identifier(token)) {
        return None;
    }
    index += 1;
    while tokens.get(index).map(String::as_str) == Some("::") {
        index += 1;
        if !tokens.get(index).is_some_and(|token| identifier(token)) {
            return None;
        }
        index += 1;
    }
    if tokens.get(index).map(String::as_str) != Some("!") {
        return None;
    }
    let group = index + 1;
    let close = guarded_calls::bounded_delimiter(tokens, group, "{", "}")?;
    // Braced invocations can be expressions too; do not drop a prefix with
    // an expression continuation as though it were a standalone item.
    let mut end = close + 1;
    let terminated = tokens.get(end).map(String::as_str) == Some(";");
    end += usize::from(terminated);
    (terminated || macro_item_boundary(tokens, end))
        .then_some(end)
        .filter(|_| close + 1 - start <= MAX_MACRO_ITEM_TOKENS)
}

fn macro_item_boundary(tokens: &[String], end: usize) -> bool {
    matches!(tokens.get(end).map(String::as_str), None | Some("}" | "#"))
        || tokens.get(end).is_some_and(|token| {
            matches!(
                token.as_str(),
                "async"
                    | "const"
                    | "enum"
                    | "extern"
                    | "fn"
                    | "impl"
                    | "macro_rules"
                    | "mod"
                    | "pub"
                    | "static"
                    | "struct"
                    | "trait"
                    | "type"
                    | "union"
                    | "unsafe"
                    | "use"
            )
        })
}

fn expression_boundary(tokens: &[String], end: usize) -> bool {
    // A guarded `if` can omit its semicolon only at a clear statement boundary.
    matches!(
        tokens.get(end).map(String::as_str),
        None | Some(
            "}" | "#"
                | "let"
                | "if"
                | "match"
                | "loop"
                | "while"
                | "for"
                | "return"
                | "break"
                | "continue"
        )
    ) || guarded_calls::statement_end(tokens, end).is_some_and(|statement_end| {
        guarded_calls::is_standalone_call_statement(&tokens[end..statement_end - 1])
    }) || unambiguous_tail(tokens, end)
}

fn unambiguous_tail(tokens: &[String], start: usize) -> bool {
    let Some(first) = tokens.get(start).map(String::as_str) else {
        return false;
    };
    if is_tail_literal(first) {
        return tail_boundary(tokens, start + 1);
    }
    if !identifier(first) {
        return false;
    }

    let mut index = start + 1;
    while tokens.get(index).map(String::as_str) == Some("::") {
        index += 1;
        if !tokens.get(index).is_some_and(|token| identifier(token)) {
            return false;
        }
        index += 1;
    }
    if tokens.get(index).map(String::as_str) == Some("(") {
        let Some(close) = matching_delimiter(tokens, index, "(", ")") else {
            return false;
        };
        tail_boundary(tokens, close + 1)
    } else {
        index == start + 1 && tail_boundary(tokens, index)
    }
}

fn is_tail_literal(token: &str) -> bool {
    matches!(token, "true" | "false")
        || (token.starts_with('"') && token.ends_with('"'))
        || (token.starts_with('\'') && token.ends_with('\'') && token.len() >= 3)
        || token.as_bytes().first().is_some_and(u8::is_ascii_digit)
}

fn tail_boundary(tokens: &[String], end: usize) -> bool {
    matches!(
        tokens.get(end).map(String::as_str),
        None | Some(";" | "}" | "#")
    )
}

fn identifier(token: &str) -> bool {
    let mut chars = token.chars();
    chars
        .next()
        .is_some_and(|first| first == '_' || first.is_alphabetic())
        && chars.all(|character| character == '_' || character.is_alphanumeric())
}
