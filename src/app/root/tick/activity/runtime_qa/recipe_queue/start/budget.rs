use crate::{execution::contract::ResourceBudgetV1, project_runtime::RuntimeOperation};

pub(super) fn recipe_resource_budget(
    operation: RuntimeOperation,
    required_tools: &[String],
) -> ResourceBudgetV1 {
    const GIB: u64 = 1024 * 1024 * 1024;
    let cargo_compilation = matches!(operation, RuntimeOperation::Build | RuntimeOperation::Test)
        && required_tools.iter().any(|tool| tool == "cargo");
    // Cargo unpacks crates in the home mount and compiles in the workspace mount.
    let (memory, temporary_disk) = if cargo_compilation { (8, 25) } else { (4, 2) };
    ResourceBudgetV1 {
        cpu_millis: 2_000,
        memory_bytes: memory * GIB,
        process_count: 128,
        temporary_disk_bytes: temporary_disk * GIB,
        output_bytes: 64 * 1024 * 1024,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cargo_compilation_has_larger_bounded_mounts_while_start_and_other_tools_keep_defaults() {
        let cargo = ["cargo".to_owned()];
        let python = ["python".to_owned()];
        let standard = recipe_resource_budget(RuntimeOperation::Build, &python);
        assert_eq!(standard.memory_bytes, 4 << 30);
        assert_eq!(standard.temporary_disk_bytes, 2 << 30);
        assert_eq!(
            recipe_resource_budget(RuntimeOperation::Start, &cargo),
            standard
        );

        for operation in [RuntimeOperation::Build, RuntimeOperation::Test] {
            let budget = recipe_resource_budget(operation, &cargo);
            assert_eq!(budget.memory_bytes, 8 << 30);
            assert_eq!(budget.temporary_disk_bytes, 25 << 30);
            assert_eq!(budget.cpu_millis, standard.cpu_millis);
            assert_eq!(budget.process_count, standard.process_count);
            assert_eq!(budget.output_bytes, standard.output_bytes);
            budget.validate().unwrap();
        }
    }
}
