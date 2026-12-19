use super::rust_identifier;

pub(super) fn parse(value: &str) -> Option<Vec<String>> {
    if value.is_empty() || value.len() > 512 {
        return None;
    }
    let names = value.split(',').collect::<Vec<_>>();
    if !(1..=8).contains(&names.len()) {
        return None;
    }
    let mut distinct = std::collections::BTreeSet::new();
    names
        .into_iter()
        .map(|name| {
            (name.len() <= 64
                && rust_identifier(name)
                && !rust_keyword(name)
                && distinct.insert(name))
            .then(|| name.to_owned())
        })
        .collect()
}

fn rust_keyword(name: &str) -> bool {
    matches!(
        name,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "gen"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "macro"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "override"
            | "priv"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "try"
            | "type"
            | "typeof"
            | "unsafe"
            | "unsized"
            | "use"
            | "virtual"
            | "where"
            | "while"
            | "yield"
            | "abstract"
            | "become"
            | "box"
            | "do"
            | "final"
    )
}
