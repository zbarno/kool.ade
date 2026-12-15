pub(in crate::core::implementation) fn validate_verification_commands(
    commands: &[String],
) -> anyhow::Result<()> {
    for (index, command) in commands.iter().enumerate() {
        let trimmed = command.trim();
        let correction = format!(
            "Invalid verification entry {}. Return only an exact runnable command, with no status annotation, result, or broker tool. Put outcomes in summary. Do not strip, split, or omit invalid entries; correct the report.",
            index + 1
        );
        anyhow::ensure!(
            !trimmed.is_empty()
                && !matches!(trimmed, "true" | ":" | "exit 0")
                && !trimmed.starts_with("command:")
                && !trimmed.starts_with("result:")
                && is_runnable_reported_command(trimmed)
                && crate::core::implementation::runner::verification_command::validate(trimmed)
                    .is_ok(),
            "{correction}"
        );
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Word(String, bool),
    Boundary,
    Group,
}

fn is_runnable_reported_command(command: &str) -> bool {
    let Ok(tokens) = tokenize(command) else {
        return false;
    };
    if !tokens
        .iter()
        .any(|token| matches!(token, Token::Word(_, _)))
    {
        return false;
    }
    let mut segment = Vec::new();
    for token in tokens.into_iter().chain([Token::Boundary]) {
        match token {
            Token::Boundary | Token::Group => {
                if segment_has_broker(&segment) || segment_has_status_suffix(&segment) {
                    return false;
                }
                segment.clear();
            }
            Token::Word(value, quoted) => segment.push((value, quoted)),
        }
    }
    true
}

fn segment_has_broker(words: &[(String, bool)]) -> bool {
    words
        .iter()
        .map(|(value, _)| value.as_str())
        .find(|value| !is_assignment(value) && !is_shell_prefix(value))
        .is_some_and(|value| value.rsplit('/').next().unwrap_or(value) == "koolade_dependency")
}

fn is_assignment(value: &str) -> bool {
    let Some((name, _)) = value.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && name.bytes().enumerate().all(|(index, byte)| {
            byte == b'_' || byte.is_ascii_alphabetic() || (index > 0 && byte.is_ascii_digit())
        })
}

fn is_shell_prefix(value: &str) -> bool {
    matches!(
        value,
        "!" | "then"
            | "do"
            | "else"
            | "elif"
            | "env"
            | "command"
            | "exec"
            | "builtin"
            | "nohup"
            | "time"
    )
}

fn segment_has_status_suffix(words: &[(String, bool)]) -> bool {
    for pair in words.windows(2) {
        if !pair[0].1 && is_dash_marker(&pair[0].0) && !pair[1].1 && is_status(&pair[1].0) {
            return true;
        }
    }
    words
        .iter()
        .enumerate()
        .skip(1)
        .any(|(index, (value, quoted))| {
            !quoted
                && is_attached_status(value)
                && (index + 1 == words.len() || value.ends_with(':'))
        })
}

fn is_dash_marker(value: &str) -> bool {
    matches!(value, "-" | "—" | "–")
}

fn is_status(value: &str) -> bool {
    let value = value
        .trim_end_matches([':', ',', '.', ';', '!'])
        .to_ascii_lowercase();
    value == "passed" || value == "failed"
}

fn is_attached_status(value: &str) -> bool {
    let value = value
        .trim_end_matches([':', ',', '.', ';', '!'])
        .to_ascii_lowercase();
    ["-", "—", "–"]
        .iter()
        .any(|marker| value.strip_prefix(marker).is_some_and(is_status))
}

fn tokenize(command: &str) -> anyhow::Result<Vec<Token>> {
    let chars = command.chars().collect::<Vec<_>>();
    let mut tokens = Vec::new();
    let mut word = String::new();
    let mut word_quoted = false;
    let mut quote = None;
    let mut index = 0;
    let mut escaped = false;
    while index < chars.len() {
        let character = chars[index];
        if escaped {
            if character != '\n' {
                word.push(character);
            }
            escaped = false;
            index += 1;
            continue;
        }
        if character == '\\' && quote != Some('\'') {
            escaped = true;
            index += 1;
            continue;
        }
        if let Some(active_quote) = quote {
            if character == active_quote {
                quote = None;
            } else {
                word.push(character);
            }
            index += 1;
            continue;
        }
        if matches!(character, '\'' | '"') {
            quote = Some(character);
            word_quoted = true;
            index += 1;
            continue;
        }
        if character == '#' && word.is_empty() {
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
            continue;
        }
        if character.is_whitespace() {
            flush_word(&mut tokens, &mut word, &mut word_quoted);
            if character == '\n' {
                tokens.push(Token::Boundary);
            }
            index += 1;
            continue;
        }
        if matches!(character, ';' | '&' | '|') {
            flush_word(&mut tokens, &mut word, &mut word_quoted);
            tokens.push(Token::Boundary);
            if chars.get(index + 1) == Some(&character) {
                index += 1;
            }
            index += 1;
            continue;
        }
        if matches!(character, '(' | ')') {
            flush_word(&mut tokens, &mut word, &mut word_quoted);
            tokens.push(Token::Group);
            index += 1;
            continue;
        }
        word.push(character);
        index += 1;
    }
    anyhow::ensure!(quote.is_none() && !escaped, "Malformed quoted command");
    flush_word(&mut tokens, &mut word, &mut word_quoted);
    Ok(tokens)
}

fn flush_word(tokens: &mut Vec<Token>, word: &mut String, quoted: &mut bool) {
    if !word.is_empty() || *quoted {
        tokens.push(Token::Word(std::mem::take(word), *quoted));
        *quoted = false;
    }
}

#[cfg(test)]
mod tests;
