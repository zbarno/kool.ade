use crate::execution::{
    contract::{ExecutionModeV1, ResourceBudgetV1},
    errors::{ExecutionError, ExecutionErrorKind},
};

#[cfg(test)]
mod tests;

#[derive(Clone, Debug)]
pub(super) struct LocalRustBuildResources {
    pub budget: ResourceBudgetV1,
    pub verification_swap_bytes: Option<u64>,
    pub lib_test_swap_bytes: Option<u64>,
}

pub(super) fn resources_for_request<'a>(
    default: &'a ResourceBudgetV1,
    opted_in: Option<&'a LocalRustBuildResources>,
    argv: &[String],
    stdin: Option<&str>,
    mode: ExecutionModeV1,
    no_policy_override: bool,
) -> &'a ResourceBudgetV1 {
    if no_policy_override
        && super::super::docker::sandbox::uses_bounded_rust_build(mode, argv, stdin)
    {
        opted_in.map_or(default, |resources| &resources.budget)
    } else {
        default
    }
}

pub(super) fn resources_from_environment() -> Result<Option<LocalRustBuildResources>, ExecutionError>
{
    const NAME: &str = "KOOLADE_LOCAL_RUST_BUILD_MEMORY_MIB";
    const DISK_NAME: &str = "KOOLADE_LOCAL_RUST_BUILD_DISK_MIB";
    const SWAP_NAME: &str = "KOOLADE_LOCAL_RUST_BUILD_SWAP_MIB";
    const LIB_TEST_SWAP_NAME: &str = "KOOLADE_LOCAL_RUST_LIB_TEST_SWAP_MIB";
    let Some(value) = std::env::var_os(NAME) else {
        if std::env::var_os(DISK_NAME).is_some()
            || std::env::var_os(SWAP_NAME).is_some()
            || std::env::var_os(LIB_TEST_SWAP_NAME).is_some()
        {
            return Err(invalid_setting(format!(
                "{DISK_NAME}, {SWAP_NAME}, and {LIB_TEST_SWAP_NAME} require {NAME} to be explicitly set"
            )));
        }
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
    let mut budget = resources_from_value(Some(value))?.expect("memory value is present");
    if let Some(value) = std::env::var_os(DISK_NAME) {
        let value = value.to_str().ok_or_else(|| {
            invalid_setting(format!(
                "{DISK_NAME} must be valid Unicode containing an integer from 4096 through 8192 MiB"
            ))
        })?;
        budget.temporary_disk_bytes = disk_bytes_from_value(Some(value))?;
    }
    let verification_swap_bytes = std::env::var_os(SWAP_NAME)
        .map(|value| {
            let value = value.to_str().ok_or_else(|| {
                invalid_setting(format!(
                    "{SWAP_NAME} must be valid Unicode containing an integer from 1 through 4096 MiB"
                ))
            })?;
            verification_swap_bytes(budget.memory_bytes, Some(value))
        })
        .transpose()?;
    let lib_test_swap_bytes = std::env::var_os(LIB_TEST_SWAP_NAME)
        .map(|value| {
            let value = value.to_str().ok_or_else(|| {
                invalid_setting(format!("{LIB_TEST_SWAP_NAME} must be valid Unicode containing an integer from 1 through 4096 MiB"))
            })?;
            bounded_swap_bytes(budget.memory_bytes, LIB_TEST_SWAP_NAME, Some(value))
        })
        .transpose()?;
    Ok(Some(LocalRustBuildResources {
        budget,
        verification_swap_bytes,
        lib_test_swap_bytes,
    }))
}

fn bounded_swap_bytes(
    memory_bytes: u64,
    name: &str,
    value: Option<&str>,
) -> Result<u64, ExecutionError> {
    let swap_bytes = value
        .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| (1..=4096).contains(value))
        .map(|value| value * 1024 * 1024)
        .ok_or_else(|| {
            invalid_setting(format!("{name} must be an integer from 1 through 4096 MiB"))
        })?;
    let total = memory_bytes.checked_add(swap_bytes).ok_or_else(|| {
        invalid_setting(format!("{name} plus configured memory exceeds 12288 MiB"))
    })?;
    if total > 12_288 * 1024 * 1024 {
        return Err(invalid_setting(format!(
            "{name} plus configured memory must not exceed 12288 MiB"
        )));
    }
    Ok(swap_bytes)
}

fn swap_bytes_from_value(value: Option<&str>) -> Result<u64, ExecutionError> {
    const NAME: &str = "KOOLADE_LOCAL_RUST_BUILD_SWAP_MIB";
    let value = value
        .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| (1..=4096).contains(value))
        .ok_or_else(|| {
            invalid_setting(format!("{NAME} must be an integer from 1 through 4096 MiB"))
        })?;
    Ok(value * 1024 * 1024)
}

fn verification_swap_bytes(memory_bytes: u64, value: Option<&str>) -> Result<u64, ExecutionError> {
    const NAME: &str = "KOOLADE_LOCAL_RUST_BUILD_MEMORY_MIB plus KOOLADE_LOCAL_RUST_BUILD_SWAP_MIB";
    let swap_bytes = swap_bytes_from_value(value)?;
    let total = memory_bytes
        .checked_add(swap_bytes)
        .ok_or_else(|| invalid_setting(format!("{NAME} exceeds 12288 MiB")))?;
    if total > 12_288 * 1024 * 1024 {
        return Err(invalid_setting(format!("{NAME} must not exceed 12288 MiB")));
    }
    Ok(swap_bytes)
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

fn disk_bytes_from_value(value: Option<&str>) -> Result<u64, ExecutionError> {
    const NAME: &str = "KOOLADE_LOCAL_RUST_BUILD_DISK_MIB";
    let value = value
        .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| (4096..=8192).contains(value))
        .ok_or_else(|| {
            invalid_setting(format!(
                "{NAME} must be an integer from 4096 through 8192 MiB"
            ))
        })?;
    Ok(value * 1024 * 1024)
}

fn invalid_setting(message: String) -> ExecutionError {
    ExecutionError::new(ExecutionErrorKind::PolicyDenied, message, false)
}
