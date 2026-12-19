use super::*;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub(in crate::core::implementation::code_review) struct NewTestBinding {
    pub(in crate::core::implementation::code_review) requirement: String,
    pub(in crate::core::implementation::code_review) changed_path: String,
    pub(in crate::core::implementation::code_review) new_test: String,
    pub(in crate::core::implementation::code_review) command: String,
}

pub(in crate::core::implementation::code_review) fn report_bindings(
    report: &str,
    checklist: &evidence::ValidatedRepairChecklist,
) -> anyhow::Result<Vec<NewTestBinding>> {
    if !checklist.requires_new_rust_tests {
        return Ok(Vec::new());
    }
    let parsed = crate::core::implementation::report::parse_report(report)?;
    let mut bindings = Vec::with_capacity(checklist.requirement_ids.len());
    let mut tests = std::collections::HashSet::new();
    for requirement in &checklist.requirement_ids {
        let matches = parsed
            .acceptance_criteria
            .iter()
            .filter(|criterion| words(&criterion.evidence).any(|word| word == requirement))
            .collect::<Vec<_>>();
        anyhow::ensure!(
            matches.len() == 1,
            "each new-test checklist item must have one exact bound report entry"
        );
        let tokens = words(&matches[0].evidence).collect::<Vec<_>>();
        let citations =
            crate::core::implementation::repair_checklist::report_citation_fields(&tokens)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "new-test checklist report binding has malformed citation fields"
                    )
                })?;
        let fields = tokens
            .iter()
            .filter_map(|word| word.split_once('='))
            .collect::<Vec<_>>();
        let changed_paths = citations
            .iter()
            .filter(|(_, key, _)| *key == "changed-path")
            .map(|(_, _, value)| *value)
            .collect::<Vec<_>>();
        let new_tests = citations
            .iter()
            .filter(|(_, key, _)| *key == "new-test")
            .map(|(_, _, value)| *value)
            .collect::<Vec<_>>();
        let command_hashes = fields
            .iter()
            .filter(|(key, _)| *key == "new-test-command-sha256")
            .map(|(_, value)| *value)
            .collect::<Vec<_>>();
        let (Some(changed_path), Some(raw_new_test), Some(command_hash)) = (
            changed_paths.first(),
            new_tests.first(),
            command_hashes.first(),
        ) else {
            anyhow::bail!(
                "new-test checklist report entry must include its application-bound command hash"
            );
        };
        anyhow::ensure!(
            changed_paths.len() == 1 && new_tests.len() == 1 && command_hashes.len() == 1,
            "new-test checklist report bindings must include exactly one path, test name, and command hash per item"
        );
        let new_test =
            crate::core::implementation::repair_checklist::reported_test_name(raw_new_test)
                .ok_or_else(|| {
                    anyhow::anyhow!("new-test checklist report binding has an invalid test name")
                })?;
        anyhow::ensure!(
            !changed_path.is_empty()
                && changed_path.len() <= 1024
                && !new_test.is_empty()
                && new_test.len() <= 256
                && command_hash.len() == 64
                && command_hash
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
                && tests.insert(new_test.to_owned()),
            "new-test checklist report bindings must be bounded with a distinct test name per item"
        );
        let commands = parsed
            .verification
            .iter()
            .filter(|command| format!("{:x}", Sha256::digest(command.as_bytes())) == *command_hash)
            .collect::<Vec<_>>();
        anyhow::ensure!(
            commands.len() == 1,
            "new-test command hash must resolve to one unique command in the bound verified report"
        );
        bindings.push(NewTestBinding {
            requirement: requirement.clone(),
            changed_path: (*changed_path).to_owned(),
            new_test: new_test.to_owned(),
            command: commands[0].as_str().to_owned(),
        });
    }
    anyhow::ensure!(
        serde_json::to_vec(&bindings)?.len() <= 8 * 1024,
        "new-test checklist report bindings exceed the review evidence bound"
    );
    Ok(bindings)
}

fn words(value: &str) -> impl Iterator<Item = &str> {
    value.split_ascii_whitespace()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checklist() -> evidence::ValidatedRepairChecklist {
        evidence::ValidatedRepairChecklist {
            text: String::new(),
            requirement_ids: vec![
                "direction_item=00000000-0000-4000-8000-000000000021/1".into(),
                "direction_item=00000000-0000-4000-8000-000000000021/2".into(),
            ],
            requires_new_rust_tests: true,
        }
    }

    fn report(first: &str, second: &str) -> String {
        let command_hash = format!("{:x}", Sha256::digest(b"cargo test"));
        serde_json::json!({
            "status":"complete", "blocker_disposition":"none", "summary":"complete",
            "acceptance_criteria":[
                {"criterion":"first", "evidence":format!("{first} new-test-command-sha256={command_hash}")},
                {"criterion":"second", "evidence":format!("{second} new-test-command-sha256={command_hash}")}
            ],
            "verification":["cargo test"], "remaining":[]
        })
        .to_string()
    }

    #[test]
    fn each_new_test_marker_has_a_distinct_exact_report_path_and_test_name() {
        let good = report(
            "direction_item=00000000-0000-4000-8000-000000000021/1 `changed-path=src/a.rs` `new-test=review_mod::review_a`.",
            "direction_item=00000000-0000-4000-8000-000000000021/2 changed-path=src/b.rs new-test=review_b",
        );
        let bindings = report_bindings(&good, &checklist()).unwrap();
        assert_eq!(bindings.len(), 2);
        assert_eq!(bindings[0].changed_path, "src/a.rs");
        assert_eq!(bindings[0].new_test, "review_mod::review_a");
        assert_eq!(bindings[0].command, "cargo test");

        let duplicate = report(
            "direction_item=00000000-0000-4000-8000-000000000021/1 changed-path=src/a.rs new-test=review_a",
            "direction_item=00000000-0000-4000-8000-000000000021/2 changed-path=src/a.rs new-test=review_a",
        );
        assert!(report_bindings(&duplicate, &checklist()).is_err());

        let same_file = report(
            "direction_item=00000000-0000-4000-8000-000000000021/1 changed-path=src/tests.rs new-test=review_a",
            "direction_item=00000000-0000-4000-8000-000000000021/2 changed-path=src/tests.rs new-test=review_b",
        );
        assert_eq!(report_bindings(&same_file, &checklist()).unwrap().len(), 2);
    }

    #[test]
    fn punctuated_and_clean_names_cannot_bind_the_same_test_twice() {
        let duplicate = report(
            "direction_item=00000000-0000-4000-8000-000000000021/1 changed-path=src/a.rs new-test=review_mod::review_a.",
            "direction_item=00000000-0000-4000-8000-000000000021/2 changed-path=src/b.rs new-test=review_mod::review_a",
        );
        assert!(report_bindings(&duplicate, &checklist()).is_err());

        let punctuated_duplicate = report(
            "direction_item=00000000-0000-4000-8000-000000000021/1 changed-path=src/a.rs new-test=review_mod::review_a.",
            "direction_item=00000000-0000-4000-8000-000000000021/2 changed-path=src/b.rs new-test=review_mod::review_a.",
        );
        assert!(report_bindings(&punctuated_duplicate, &checklist()).is_err());

        let multiple_raw_tokens = report(
            "direction_item=00000000-0000-4000-8000-000000000021/1 changed-path=src/a.rs new-test=review_a new-test=review_a.",
            "direction_item=00000000-0000-4000-8000-000000000021/2 changed-path=src/b.rs new-test=review_b",
        );
        assert!(report_bindings(&multiple_raw_tokens, &checklist()).is_err());

        let mixed_wrapped_duplicate = report(
            "direction_item=00000000-0000-4000-8000-000000000021/1 changed-path=src/a.rs `changed-path=src/a.rs` new-test=review_a",
            "direction_item=00000000-0000-4000-8000-000000000021/2 changed-path=src/b.rs new-test=review_b",
        );
        assert!(report_bindings(&mixed_wrapped_duplicate, &checklist()).is_err());
    }

    #[test]
    fn command_hash_must_resolve_to_one_verified_report_command() {
        let valid = report(
            "direction_item=00000000-0000-4000-8000-000000000021/1 changed-path=src/a.rs new-test=review_a",
            "direction_item=00000000-0000-4000-8000-000000000021/2 changed-path=src/b.rs new-test=review_b",
        );
        let mut duplicated_command = serde_json::from_str::<serde_json::Value>(&valid).unwrap();
        duplicated_command["verification"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!("cargo test"));
        assert!(report_bindings(&duplicated_command.to_string(), &checklist()).is_err());

        let unbound = valid.replace(" new-test-command-sha256=", " provider-claim=");
        assert!(report_bindings(&unbound, &checklist()).is_err());
    }
}
