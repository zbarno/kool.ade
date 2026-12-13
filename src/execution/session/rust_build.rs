use crate::execution::{
    contract::ResourceBudgetV1,
    errors::{ExecutionError, ExecutionErrorKind},
};

pub(super) fn resources_for_request<'a>(
    default: &'a ResourceBudgetV1,
    opted_in: Option<&'a ResourceBudgetV1>,
    argv: &[String],
    stdin: Option<&str>,
    no_policy_override: bool,
) -> &'a ResourceBudgetV1 {
    if no_policy_override
        && matches!(argv, [shell, flag] if shell == "sh" && flag == "-s")
        && super::super::docker::sandbox::uses_bounded_cargo_script(stdin)
    {
        opted_in.unwrap_or(default)
    } else {
        default
    }
}

pub(super) fn resources_from_environment() -> Result<Option<ResourceBudgetV1>, ExecutionError> {
    const NAME: &str = "KOOLADE_LOCAL_RUST_BUILD_MEMORY_MIB";
    let Some(value) = std::env::var_os(NAME) else {
        return Ok(None);
    };
    let value = value.to_str().ok_or_else(|| {
        ExecutionError::new(
            ExecutionErrorKind::PolicyDenied,
            format!(
                "{NAME} must be valid Unicode containing an integer from 4096 through 12288 MiB"
            ),
            false,
        )
    })?;
    resources_from_value(Some(value))
}

fn resources_from_value(value: Option<&str>) -> Result<Option<ResourceBudgetV1>, ExecutionError> {
    const NAME: &str = "KOOLADE_LOCAL_RUST_BUILD_MEMORY_MIB";
    let Some(value) = value else {
        return Ok(None);
    };
    let mib = value
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| value.parse::<u64>().ok())
        .flatten()
        .filter(|value| (4096..=12288).contains(value))
        .ok_or_else(|| {
            ExecutionError::new(
                ExecutionErrorKind::PolicyDenied,
                format!("{NAME} must be an integer from 4096 through 12288 MiB"),
                false,
            )
        })?;
    Ok(Some(ResourceBudgetV1 {
        memory_bytes: mib * 1024 * 1024,
        ..ResourceBudgetV1::default()
    }))
}

#[cfg(test)]
mod tests {
    use super::{resources_for_request, resources_from_value};
    use crate::execution::{contract::ResourceBudgetV1, errors::ExecutionError};

    #[test]
    fn local_rust_build_budget_applies_only_to_exact_unoverridden_shell_request() {
        let default = ResourceBudgetV1::default();
        let opted_in = ResourceBudgetV1 {
            memory_bytes: 8192 * 1024 * 1024,
            ..ResourceBudgetV1::default()
        };
        let argv = vec!["sh".to_owned(), "-s".to_owned()];
        let exact_build = "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=1; /bin/sh -c 'cargo test --locked --offline --lib issue_source'";
        let exact_nextest = "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=1; /bin/sh -c 'cargo nextest run --locked --offline --lib issue_intake'";

        assert_eq!(
            resources_for_request(&default, Some(&opted_in), &argv, Some(exact_build), true),
            &opted_in
        );
        assert_eq!(
            resources_for_request(&default, Some(&opted_in), &argv, Some(exact_nextest), true),
            &opted_in
        );
        assert_eq!(
            resources_for_request(&default, None, &argv, Some(exact_build), true),
            &default
        );
        assert_eq!(
            resources_for_request(&default, Some(&opted_in), &argv, Some("git status"), true,),
            &default
        );
        assert_eq!(
            resources_for_request(&default, Some(&opted_in), &argv, Some(exact_build), false),
            &default
        );
        for argv in [
            vec!["/bin/sh".to_owned(), "-s".to_owned()],
            vec!["sh".to_owned(), "-c".to_owned()],
            vec!["cargo".to_owned(), "test".to_owned()],
        ] {
            assert_eq!(
                resources_for_request(&default, Some(&opted_in), &argv, Some(exact_build), true),
                &default
            );
        }
    }

    #[test]
    fn local_rust_build_setting_accepts_only_bounded_ascii_decimal_values() {
        let resources = resources_from_value(Some("8192")).unwrap().unwrap();
        assert_eq!(resources.memory_bytes, 8192 * 1024 * 1024);
        assert!(resources_from_value(None).unwrap().is_none());
        let upper_bound = resources_from_value(Some("12288")).unwrap().unwrap();
        assert_eq!(upper_bound.memory_bytes, 12288 * 1024 * 1024);
        for invalid in ["", "4095", "12289", "4GiB", " 4096", "+4096", "٤٠٩٦"] {
            let result: Result<Option<ResourceBudgetV1>, ExecutionError> =
                resources_from_value(Some(invalid));
            assert!(result.is_err(), "accepted {invalid:?}");
        }
    }
}
