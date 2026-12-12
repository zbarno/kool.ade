use super::*;

const CHILD_ACTION: &str = "KOOLADE_REFERENCE_CHILD_ACTION";
const CHILD_STORE: &str = "KOOLADE_REFERENCE_CHILD_STORE";
const CHILD_PROJECT: &str = "KOOLADE_REFERENCE_CHILD_PROJECT";
const CHILD_BINDING: &str = "KOOLADE_REFERENCE_CHILD_BINDING";

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn cross_process_reference_mutations_are_observed_by_existing_leases() {
    // Production boundary: separate application process replaces/removes the durable
    // generation while an existing lease requests bytes. A unit-only store clone cannot
    // establish interprocess fencing. Private temp files only; no Docker/SSH/provider;
    // setup cost is two short subprocess launches.
    let (_root, store, binding) = fixture();
    store
        .atomic_write("planning/imports/reference.md", b"same synthetic bytes")
        .unwrap();
    select(
        &store,
        "planning/imports/reference.md",
        binding.clone(),
        &store.revision().unwrap(),
    )
    .unwrap();
    let first = prepare_lease(&store, &binding).unwrap().unwrap();
    run_child("clear", &store, &binding);
    assert!(
        first
            .chunk(&PlannerReferenceChunkRequest { offset: 0 })
            .is_err()
    );

    run_child("select", &store, &binding);
    let second = prepare_lease(&store, &binding).unwrap().unwrap();
    assert_ne!(first.generation, second.generation);
    assert!(
        first
            .chunk(&PlannerReferenceChunkRequest { offset: 0 })
            .is_err()
    );
    assert_eq!(
        second
            .chunk(&PlannerReferenceChunkRequest { offset: 0 })
            .unwrap()
            .text,
        "same synthetic bytes"
    );
}

#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
#[test]
fn unsupported_host_fails_before_import_or_selection_record_access() {
    // Production boundary: unsupported platforms reject private references before
    // selection state or import contents are read. Synthetic temp files only; no
    // external dependencies; low setup cost.
    let (_root, store, binding) = fixture();
    store
        .atomic_write("planning/imports/reference.md", b"synthetic content")
        .unwrap();
    let expected_record = record_path(&binding);
    assert!(
        select(
            &store,
            "planning/imports/reference.md",
            binding.clone(),
            "synthetic-revision",
        )
        .unwrap_err()
        .contains("only on Linux")
    );
    assert!(!store.root.join(expected_record).exists());
    assert!(
        has_selection(
            &store,
            store.project_id,
            &binding.task_id,
            &binding.feature_id
        )
        .is_err()
    );
    assert!(prepare_lease(&store, &binding).is_err());
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn cross_process_child_operation() {
    let Ok(action) = std::env::var(CHILD_ACTION) else {
        return;
    };
    child_mutate(&action);
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn child_mutate(action: &str) {
    let root = std::path::PathBuf::from(std::env::var_os(CHILD_STORE).unwrap());
    let project_id = std::env::var(CHILD_PROJECT).unwrap().parse().unwrap();
    let binding: PlannerReferenceBinding =
        serde_json::from_str(&std::env::var(CHILD_BINDING).unwrap()).unwrap();
    let store = PlanningStore::new(
        project_id,
        root,
        crate::artifacts::planning_store::StoreMode::ManagedLocal,
    );
    match action {
        "clear" => clear(&store, &binding, &store.revision().unwrap()).unwrap(),
        "select" => {
            select(
                &store,
                "planning/imports/reference.md",
                binding,
                &store.revision().unwrap(),
            )
            .unwrap();
        }
        _ => panic!("unknown child operation"),
    }
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn run_child(action: &str, store: &PlanningStore, binding: &PlannerReferenceBinding) {
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "artifacts::reference_selection::tests::independent::cross_process_child_operation",
        ])
        .env(CHILD_ACTION, action)
        .env(CHILD_STORE, &store.root)
        .env(CHILD_PROJECT, store.project_id.to_string())
        .env(CHILD_BINDING, serde_json::to_string(binding).unwrap())
        .status()
        .unwrap();
    assert!(status.success());
}
