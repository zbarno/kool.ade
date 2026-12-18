use super::matching_delimiter;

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
            return Some(end + usize::from(tokens.get(end).map(String::as_str) == Some(";")));
        }
        end += 1;
        if tokens.get(end).map(String::as_str) == Some("if") {
            if_start = end;
            continue;
        }
        if tokens.get(end).map(String::as_str) == Some("{") {
            end = matching_delimiter(tokens, end, "{", "}")? + 1;
            return Some(end + usize::from(tokens.get(end).map(String::as_str) == Some(";")));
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
    while index + 1 < tokens.len() && tokens[index + 1] != "!" {
        if matches!(tokens[index].as_str(), ";" | "{" | "}") {
            return None;
        }
        index += 1;
    }
    if tokens.get(index + 1).map(String::as_str) != Some("!") {
        return None;
    }
    let group = index + 2;
    let close = match tokens.get(group).map(String::as_str)? {
        "(" => matching_delimiter(tokens, group, "(", ")")?,
        "[" => matching_delimiter(tokens, group, "[", "]")?,
        "{" => matching_delimiter(tokens, group, "{", "}")?,
        _ => return None,
    };
    Some(close + 1 + usize::from(tokens.get(close + 1).map(String::as_str) == Some(";")))
}
