pub(super) fn direction_source_references(text: &str, items: &[u8]) -> Vec<(u8, Vec<String>)> {
    let mut output = Vec::new();
    let mut active = None;
    for token in text.split_whitespace() {
        if let Some(number) = items
            .iter()
            .copied()
            .find(|number| token == format!("item-{number}"))
        {
            active = Some(number);
            output.push((number, Vec::new()));
            continue;
        }
        let Some(number) = active else { continue };
        let Some((item_number, paths)) = output.last_mut() else {
            continue;
        };
        if *item_number != number {
            continue;
        }
        let candidate = token
            .strip_prefix("require-source-change=")
            .unwrap_or(token)
            .trim_matches(|character: char| {
                matches!(
                    character,
                    '`' | '\''
                        | '"'
                        | '('
                        | ')'
                        | '['
                        | ']'
                        | '{'
                        | '}'
                        | ','
                        | '.'
                        | ';'
                        | ':'
                        | '!'
                        | '?'
                )
            });
        if super::safe_rust_path(candidate)
            && candidate.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'/' | b'.')
            })
            && candidate.len() <= 96
            && !paths.iter().any(|path| path == candidate)
        {
            paths.push(candidate.to_owned());
        }
    }
    output
}
