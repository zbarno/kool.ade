use super::super::command::contains_token_marker;

const MAX_TRACKED_TESTS: usize = 16;

pub(super) fn failed_libtest_names(
    outputs: [&str; 2],
    tracked: &[String],
    filter: &str,
) -> Vec<String> {
    let mut tracked_failures = Vec::new();
    let mut new_failures = Vec::new();
    for output in outputs {
        for line in output
            .lines()
            .take(512)
            .take_while(|line| *line != "failures:")
        {
            let Some(record) = line.strip_prefix("test ") else {
                continue;
            };
            let Some((name, status)) = record.split_once(" ... ") else {
                continue;
            };
            if status.trim() != "FAILED" || !safe_test_name(name) || !name.contains(filter) {
                continue;
            }
            let bucket = if tracked.iter().any(|tracked| tracked == name) {
                &mut tracked_failures
            } else {
                &mut new_failures
            };
            if !bucket.iter().any(|existing| existing == name) && bucket.len() < MAX_TRACKED_TESTS {
                bucket.push(name.to_owned());
            }
        }
    }
    tracked_failures
        .into_iter()
        .chain(new_failures)
        .take(MAX_TRACKED_TESTS)
        .collect()
}

pub(super) fn failed_tracked_libtest_names(output: &str, tracked: &[String]) -> Vec<String> {
    output
        .lines()
        .take(512)
        .take_while(|line| *line != "failures:")
        .filter_map(|line| {
            let record = line.strip_prefix("test ")?;
            let (name, status) = record.split_once(" ... ")?;
            (status.trim() == "FAILED"
                && safe_test_name(name)
                && tracked.iter().any(|tracked| tracked == name))
            .then(|| name.to_owned())
        })
        .fold(Vec::new(), |mut names, name| {
            if !names.iter().any(|existing| existing == &name) && names.len() < MAX_TRACKED_TESTS {
                names.push(name);
            }
            names
        })
}

pub(super) fn passed_libtest_names(output: &str, tracked: &[String]) -> Vec<String> {
    output
        .lines()
        .take(512)
        .take_while(|line| *line != "failures:")
        .filter_map(|line| {
            let record = line.strip_prefix("test ")?;
            let (name, status) = record.split_once(" ... ")?;
            (status.trim() == "ok"
                && safe_test_name(name)
                && tracked.iter().any(|tracked| tracked == name))
            .then(|| name.to_owned())
        })
        .fold(Vec::new(), |mut names, name| {
            if !names.iter().any(|existing| existing == &name) && names.len() < MAX_TRACKED_TESTS {
                names.push(name);
            }
            names
        })
}

pub(super) fn matching_libtest_names(
    outputs: [&str; 2],
    required_filter: &str,
    command_filter: Option<&str>,
    tracked: &[String],
) -> (Vec<String>, Vec<String>) {
    let mut failed = Vec::new();
    let mut passed = Vec::new();
    for line in outputs.into_iter().flat_map(|output| {
        output
            .lines()
            .take(512)
            .take_while(|line| *line != "failures:")
    }) {
        let Some(record) = line.strip_prefix("test ") else {
            continue;
        };
        let Some((name, status)) = record.split_once(" ... ") else {
            continue;
        };
        if !safe_test_name(name)
            || !name.contains(required_filter)
            || command_filter.is_some_and(|filter| !name.contains(filter))
        {
            continue;
        }
        let target = match status.trim() {
            "FAILED" => &mut failed,
            "ok" => &mut passed,
            _ => continue,
        };
        if !target.iter().any(|existing| existing == name) {
            target.push(name.to_owned());
        }
    }
    for names in [&mut failed, &mut passed] {
        names.sort_by_key(|name| !tracked.iter().any(|tracked| tracked == name));
        names.truncate(MAX_TRACKED_TESTS);
    }
    (failed, passed)
}

pub(super) fn safe_test_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 160
        && name.is_ascii()
        && !name.starts_with(':')
        && !name.ends_with(':')
        && !name.contains(":::")
        && crate::harness::safe_activity_text(name) == name
        && !contains_token_marker(name)
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':'))
}
