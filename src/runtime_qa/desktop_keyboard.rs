pub(super) fn character(character: char) -> Result<(u32, bool), &'static str> {
    Ok(match character {
        'a'..='z' => (character as u32, false),
        'A'..='Z' => (character.to_ascii_lowercase() as u32, true),
        '0'..='9' | ' ' => (character as u32, false),
        '\n' => (0xff0d, false),
        '\t' => (0xff09, false),
        _ => {
            return Err("typed character is not supported by the deterministic US keyboard map");
        }
    })
}

pub(super) fn key(name: &str) -> Result<u32, &'static str> {
    Ok(match name.to_ascii_lowercase().as_str() {
        "ctrl" | "control" => 0xffe3,
        "shift" => 0xffe1,
        "alt" => 0xffe9,
        "enter" | "return" => 0xff0d,
        "escape" | "esc" => 0xff1b,
        "tab" => 0xff09,
        "backspace" => 0xff08,
        "delete" => 0xffff,
        value if value.len() == 1 => value.as_bytes()[0].to_ascii_lowercase() as u32,
        _ => return Err("key chord contains an unsupported key name"),
    })
}
