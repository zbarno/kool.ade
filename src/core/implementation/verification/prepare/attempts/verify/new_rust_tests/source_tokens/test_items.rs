const MAX_ATTRIBUTE_PREFIX_TOKENS: usize = 16_384;
mod guarded_calls;
mod guarded_ranges;

pub(super) fn without_cfg_test_items(tokens: Vec<String>) -> Option<Vec<String>> {
    if inner_cfg_test_file(&tokens)? {
        return Some(Vec::new());
    }
    let mut output = Vec::with_capacity(tokens.len());
    let mut index = 0;
    while index < tokens.len() {
        if tokens.get(index).map(String::as_str) == Some("#") {
            if tokens.get(index + 1).map(String::as_str) == Some("!") {
                let end = matching_delimiter(&tokens, index + 2, "[", "]")? + 1;
                output.extend_from_slice(&tokens[index..end]);
                index = end;
                continue;
            }
            let (item, test_only) = attributed_item(&tokens, index)?;
            if item == index {
                return None;
            }
            if test_only {
                let end = test_item_end(&tokens, item)?;
                index = end;
                continue;
            }
            output.extend_from_slice(&tokens[index..item]);
            index = item;
            continue;
        }
        output.push(tokens[index].clone());
        index += 1;
    }
    reject_nested_test_inner_attributes(&output)?;
    Some(output)
}

fn inner_cfg_test_file(tokens: &[String]) -> Option<bool> {
    let mut index = 0;
    let mut test_only = false;
    while tokens.get(index).map(String::as_str) == Some("#")
        && tokens.get(index + 1).map(String::as_str) == Some("!")
    {
        if tokens.get(index + 2).map(String::as_str) != Some("[") {
            return None;
        }
        let close =
            matching_delimiter_bounded(tokens, index + 2, "[", "]", MAX_ATTRIBUTE_PREFIX_TOKENS)?;
        test_only |= is_test_cfg_attribute(&tokens[index + 3..close])?;
        index = close + 1;
    }
    Some(test_only)
}

fn attributed_item(tokens: &[String], start: usize) -> Option<(usize, bool)> {
    if tokens.get(start).map(String::as_str) != Some("#")
        || tokens.get(start + 1).map(String::as_str) != Some("[")
    {
        return Some((start, false));
    }
    let mut index = start;
    let mut test_only = false;
    while tokens.get(index).map(String::as_str) == Some("#")
        && tokens.get(index + 1).map(String::as_str) == Some("[")
    {
        let close =
            matching_delimiter_bounded(tokens, index + 1, "[", "]", MAX_ATTRIBUTE_PREFIX_TOKENS)?;
        let attribute = &tokens[index + 2..close];
        test_only |= is_test_cfg_attribute(attribute)?;
        test_only |= is_test_attribute(attribute)?;
        index = close + 1;
        if index - start > MAX_ATTRIBUTE_PREFIX_TOKENS {
            return None;
        }
    }
    while tokens.get(index).map(String::as_str) == Some("pub") {
        index += 1;
        if tokens.get(index).map(String::as_str) == Some("(") {
            index = matching_delimiter(tokens, index, "(", ")")? + 1;
        }
    }
    while matches!(
        tokens.get(index).map(String::as_str),
        Some("async" | "unsafe" | "const" | "default")
    ) {
        index += 1;
    }
    if tokens.get(index).map(String::as_str) == Some("extern") {
        index += 1;
        if tokens
            .get(index)
            .is_some_and(|token| token.starts_with('"'))
        {
            index += 1;
        }
    }
    Some((index, test_only))
}

fn is_test_cfg_attribute(attribute: &[String]) -> Option<bool> {
    if attribute.first().map(String::as_str) != Some("cfg") {
        if attribute.first().map(String::as_str) == Some("cfg_attr")
            && attribute.iter().any(|token| token == "test")
        {
            return None;
        }
        return Some(false);
    }
    if attribute.len() < 4
        || attribute.get(1).map(String::as_str) != Some("(")
        || attribute.last().map(String::as_str) != Some(")")
    {
        return None;
    }
    let predicate = &attribute[2..attribute.len() - 1];
    if tokens_equal(predicate, &["test"]) {
        return Some(true);
    }
    if tokens_equal(predicate, &["not", "(", "test", ")"]) {
        return Some(false);
    }
    if predicate.first().map(String::as_str) == Some("all")
        && predicate.get(1).map(String::as_str) == Some("(")
        && predicate.last().map(String::as_str) == Some(")")
    {
        let arguments = cfg_arguments(&predicate[2..predicate.len() - 1])?;
        if arguments
            .iter()
            .any(|argument| tokens_equal(argument, &["test"]))
            && arguments
                .iter()
                .filter(|argument| !tokens_equal(argument, &["test"]))
                .all(|argument| !argument.iter().any(|token| token == "test"))
        {
            return Some(true);
        }
    }
    if tokens_equal(predicate, &["any", "(", ")"]) {
        return Some(true);
    }
    if predicate.iter().any(|token| token == "test") {
        None
    } else {
        Some(false)
    }
}

fn tokens_equal(tokens: &[String], expected: &[&str]) -> bool {
    tokens.len() == expected.len()
        && tokens
            .iter()
            .zip(expected)
            .all(|(token, expected)| token == expected)
}

fn cfg_arguments(predicate: &[String]) -> Option<Vec<&[String]>> {
    let mut arguments = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < predicate.len() {
        match predicate[index].as_str() {
            "(" => index = matching_delimiter(predicate, index, "(", ")")? + 1,
            "[" => index = matching_delimiter(predicate, index, "[", "]")? + 1,
            "{" => index = matching_delimiter(predicate, index, "{", "}")? + 1,
            "," => {
                if start == index {
                    return None;
                }
                arguments.push(&predicate[start..index]);
                start = index + 1;
                index += 1;
            }
            _ => index += 1,
        }
    }
    if start == predicate.len() {
        return None;
    }
    arguments.push(&predicate[start..]);
    Some(arguments)
}

fn is_test_attribute(attribute: &[String]) -> Option<bool> {
    if tokens_equal(attribute, &["test"]) {
        return Some(true);
    }
    if attribute.first().map(String::as_str) != Some("tokio")
        || attribute.get(1).map(String::as_str) != Some("::")
        || attribute.get(2).map(String::as_str) != Some("test")
    {
        return Some(false);
    }
    match attribute.get(3).map(String::as_str) {
        None => Some(true),
        Some("(") if matching_delimiter(attribute, 3, "(", ")")? + 1 == attribute.len() => {
            Some(true)
        }
        _ => None,
    }
}

fn reject_nested_test_inner_attributes(tokens: &[String]) -> Option<()> {
    for index in 0..tokens.len().saturating_sub(2) {
        if tokens[index] == "#" && tokens[index + 1] == "!" && tokens[index + 2] == "[" {
            let close = matching_delimiter(tokens, index + 2, "[", "]")?;
            if is_test_cfg_attribute(&tokens[index + 3..close])? {
                return None;
            }
        }
    }
    Some(())
}

fn test_item_end(tokens: &[String], item: usize) -> Option<usize> {
    match tokens.get(item).map(String::as_str)? {
        "mod" => {
            let declaration = item + 2;
            match tokens.get(declaration).map(String::as_str)? {
                ";" => Some(declaration + 1),
                "{" => Some(matching_delimiter(tokens, declaration, "{", "}")? + 1),
                _ => None,
            }
        }
        "fn" => item_body_end(tokens, item + 1),
        "use" | "let" => guarded_ranges::semicolon_end(tokens, item),
        "if" => guarded_ranges::if_expression_end(tokens, item),
        _ => guarded_calls::statement_end(tokens, item)
            .or_else(|| guarded_ranges::macro_item_end(tokens, item)),
    }
}

fn item_body_end(tokens: &[String], start: usize) -> Option<usize> {
    let mut index = start;
    while index < tokens.len() {
        match tokens[index].as_str() {
            "(" => index = matching_delimiter(tokens, index, "(", ")")? + 1,
            "[" => index = matching_delimiter(tokens, index, "[", "]")? + 1,
            "{" => return Some(matching_delimiter(tokens, index, "{", "}")? + 1),
            ";" => return Some(index + 1),
            _ => index += 1,
        }
    }
    None
}

fn matching_delimiter(tokens: &[String], start: usize, open: &str, close: &str) -> Option<usize> {
    matching_delimiter_bounded(tokens, start, open, close, tokens.len())
}

fn matching_delimiter_bounded(
    tokens: &[String],
    start: usize,
    open: &str,
    close: &str,
    max_tokens: usize,
) -> Option<usize> {
    let mut depth = 0usize;
    let mut index = start;
    while index < tokens.len() && index - start < max_tokens {
        let token = &tokens[index];
        if token == open {
            depth = depth.checked_add(1)?;
        } else if token == close {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(index);
            }
        }
        index += 1;
    }
    None
}
