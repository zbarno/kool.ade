use super::rust_identifier;

/// Returns the recognized citation fields and the token positions they occupy.
/// A field may be plain or wrapped in exactly one pair of Markdown backticks.
/// Malformed attempts to cite either reserved field invalidate the row.
pub(crate) fn report_citation_fields<'a>(
    tokens: &[&'a str],
) -> Option<Vec<(usize, &'a str, &'a str)>> {
    let mut fields = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let citation_like = token.contains("changed-path=") || token.contains("new-test=");
        if !citation_like {
            continue;
        }
        let wrapped = token.starts_with('`');
        let unwrapped = if let Some(value) = token.strip_prefix('`') {
            value
                .strip_suffix("`.")
                .or_else(|| value.strip_suffix('`'))?
        } else if token.ends_with('`') {
            return None;
        } else {
            *token
        };
        if unwrapped.contains('`') {
            return None;
        }
        let (key, value) = unwrapped.split_once('=')?;
        if !matches!(key, "changed-path" | "new-test") || value.is_empty() {
            return None;
        }
        if key == "new-test" && wrapped && value.contains('.') {
            return None;
        }
        fields.push((index, key, value));
    }
    Some(fields)
}

pub(crate) fn reported_test_name(name: &str) -> Option<&str> {
    if test_leaf(name).is_some() {
        return Some(name);
    }
    let name_without_sentence_period = name.strip_suffix('.')?;
    test_leaf(name_without_sentence_period).map(|_| name_without_sentence_period)
}

pub(crate) fn test_leaf(name: &str) -> Option<&str> {
    let mut parts = name.split("::");
    let first = parts.next()?;
    let last = name.rsplit("::").next()?;
    (parts.all(rust_identifier) && rust_identifier(first) && rust_identifier(last)).then_some(last)
}

#[cfg(test)]
#[test]
fn report_test_name_accepts_one_sentence_final_period_only() {
    assert_eq!(
        reported_test_name("repair::loads_state."),
        Some("repair::loads_state")
    );
    for invalid in ["loads_state..", "loads.state", "loads_state!", ".", ""] {
        assert_eq!(reported_test_name(invalid), None, "{invalid:?}");
    }
}

#[cfg(test)]
#[test]
fn report_citation_fields_accept_only_one_exact_backtick_pair() {
    let fields =
        report_citation_fields(&["`changed-path=src/demo.rs`", "`new-test=example_check`"])
            .unwrap();
    assert_eq!(
        fields,
        [
            (0, "changed-path", "src/demo.rs"),
            (1, "new-test", "example_check")
        ]
    );

    for invalid in [
        "`changed-path=src/demo.rs",
        "changed-path=src/demo.rs`",
        "``changed-path=src/demo.rs``",
        "`changed-path=`src/demo.rs``",
        "` changed-path=src/demo.rs `",
    ] {
        assert!(report_citation_fields(&[invalid]).is_none(), "{invalid:?}");
    }
}

#[cfg(test)]
#[test]
fn report_citation_fields_rejects_periods_inside_wrapped_test_names() {
    for invalid in ["`new-test=example_test.`", "`new-test=example_test.`."] {
        assert!(report_citation_fields(&[invalid]).is_none(), "{invalid:?}");
    }

    assert!(report_citation_fields(&["new-test=example_test."]).is_some());
    assert!(report_citation_fields(&["`new-test=example_test`."]).is_some());
    assert_eq!(reported_test_name("example_test."), Some("example_test"));
}
