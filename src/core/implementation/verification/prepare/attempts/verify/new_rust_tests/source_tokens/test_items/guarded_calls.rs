const MAX_STATEMENT_TOKENS: usize = 16_384;
const MAX_TOKEN_TREE_DEPTH: usize = 256;

pub(super) fn statement_end(tokens: &[String], start: usize) -> Option<usize> {
    let limit = start.checked_add(MAX_STATEMENT_TOKENS)?.min(tokens.len());
    let mut index = start;
    while index < limit {
        match tokens[index].as_str() {
            "(" => index = bounded_delimiter(tokens, index, "(", ")")? + 1,
            "[" => index = bounded_delimiter(tokens, index, "[", "]")? + 1,
            "{" => index = bounded_delimiter(tokens, index, "{", "}")? + 1,
            ";" => {
                return is_supported_statement(&tokens[start..index]).then_some(index + 1);
            }
            _ => index += 1,
        }
    }
    None
}

pub(super) fn is_standalone_call_statement(tokens: &[String]) -> bool {
    tokens.len() <= MAX_STATEMENT_TOKENS && is_supported_statement(tokens)
}

fn is_supported_statement(tokens: &[String]) -> bool {
    if tokens.is_empty() || tokens.len() > MAX_STATEMENT_TOKENS {
        return false;
    }
    let mut index = 0;
    if !path(tokens, &mut index) {
        return false;
    }

    if tokens.get(index).map(String::as_str) == Some("!") {
        index += 1;
        let Some(open) = tokens.get(index).map(String::as_str) else {
            return false;
        };
        let close = match open {
            "(" => bounded_delimiter(tokens, index, "(", ")"),
            "[" => bounded_delimiter(tokens, index, "[", "]"),
            "{" => bounded_delimiter(tokens, index, "{", "}"),
            _ => None,
        };
        return close == Some(tokens.len() - 1) && safe_token_trees(tokens);
    }

    let mut called = false;
    while index < tokens.len() {
        if tokens[index] == "(" {
            let Some(close) = bounded_delimiter(tokens, index, "(", ")") else {
                return false;
            };
            if !arguments(&tokens[index + 1..close]) {
                return false;
            }
            called = true;
            index = close + 1;
        } else if tokens[index] == "?" {
            if !called {
                return false;
            }
            index += 1;
        } else if tokens[index] == "." {
            if !tokens.get(index + 1).is_some_and(|token| identifier(token)) {
                return false;
            }
            index += 2;
            if tokens.get(index).map(String::as_str) != Some("(") {
                return false;
            }
        } else {
            return false;
        }
    }
    called
}

fn arguments(tokens: &[String]) -> bool {
    if !safe_token_trees(tokens) {
        return false;
    }
    let mut index = 0;
    let mut has_argument = false;
    let mut after_comma = false;
    while index < tokens.len() {
        match tokens[index].as_str() {
            "(" => match bounded_delimiter(tokens, index, "(", ")") {
                Some(close) => {
                    has_argument = true;
                    after_comma = false;
                    index = close + 1;
                }
                None => return false,
            },
            "[" => match bounded_delimiter(tokens, index, "[", "]") {
                Some(close) => {
                    has_argument = true;
                    after_comma = false;
                    index = close + 1;
                }
                None => return false,
            },
            "{" => match bounded_delimiter(tokens, index, "{", "}") {
                Some(close) => {
                    has_argument = true;
                    after_comma = false;
                    index = close + 1;
                }
                None => return false,
            },
            "," if !has_argument || after_comma => return false,
            "," => {
                after_comma = true;
                has_argument = false;
                index += 1;
            }
            _ => {
                has_argument = true;
                after_comma = false;
                index += 1;
            }
        }
    }
    has_argument || after_comma || tokens.is_empty()
}

fn path(tokens: &[String], index: &mut usize) -> bool {
    if !tokens.get(*index).is_some_and(|token| identifier(token)) {
        return false;
    }
    *index += 1;
    while tokens.get(*index).map(String::as_str) == Some("::") {
        *index += 1;
        if !tokens.get(*index).is_some_and(|token| identifier(token)) {
            return false;
        }
        *index += 1;
    }
    true
}

fn identifier(token: &str) -> bool {
    let mut chars = token.chars();
    chars
        .next()
        .is_some_and(|first| first == '_' || first.is_alphabetic())
        && chars.all(|character| character == '_' || character.is_alphanumeric())
}

fn safe_token_trees(tokens: &[String]) -> bool {
    let mut expected_closers = Vec::new();
    for token in tokens {
        let closer = match token.as_str() {
            "#" => return false,
            "(" => Some(")"),
            "[" => Some("]"),
            "{" => Some("}"),
            ")" | "]" | "}" => {
                if expected_closers.pop() != Some(token.as_str()) {
                    return false;
                }
                None
            }
            _ => None,
        };
        if let Some(closer) = closer {
            if expected_closers.len() == MAX_TOKEN_TREE_DEPTH {
                return false;
            }
            expected_closers.push(closer);
        }
    }
    expected_closers.is_empty()
}

pub(super) fn bounded_delimiter(
    tokens: &[String],
    start: usize,
    open: &str,
    close: &str,
) -> Option<usize> {
    let limit = start.checked_add(MAX_STATEMENT_TOKENS)?.min(tokens.len());
    if tokens.get(start).map(String::as_str) != Some(open) {
        return None;
    }
    let mut expected_closers = Vec::new();
    let mut index = start;
    while index < limit {
        let expected = match tokens[index].as_str() {
            "(" => Some(")"),
            "[" => Some("]"),
            "{" => Some("}"),
            ")" | "]" | "}" => {
                if expected_closers.pop() != Some(tokens[index].as_str()) {
                    return None;
                }
                if expected_closers.is_empty() {
                    return (tokens[index] == close).then_some(index);
                }
                None
            }
            _ => None,
        };
        if let Some(expected) = expected {
            if expected_closers.len() == MAX_TOKEN_TREE_DEPTH {
                return None;
            }
            expected_closers.push(expected);
        }
        index += 1;
    }
    None
}
