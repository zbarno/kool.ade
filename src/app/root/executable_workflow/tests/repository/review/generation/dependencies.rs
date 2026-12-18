//! Exercises persisted expansion, capacity claims, native review and actual Git
//! ancestry in the rootless repository test. A scheduler unit test cannot
//! establish which reviewed files were present in the assigned child checkout.
use super::*;
use crate::artifacts::{planning_store::PlanningStore, task_docs::TaskDocument};
use std::{collections::BTreeSet, path::Path};

pub(super) fn five_children(app: &KooladeApp) -> String {
    use crate::harness::prompt_catalog::TaskGraphV1;
    let mut graph: TaskGraphV1 = serde_json::from_str(&native::decomposer_graph(app)).unwrap();
    assert_eq!(graph.tasks.len(), 5);
    let templates = graph.tasks.clone();
    let namespace = Uuid::parse_str(&graph.feature_uid).unwrap();
    let ids =
        ["A", "B", "C", "D", "E"].map(|name| Uuid::new_v5(&namespace, name.as_bytes()).to_string());
    graph.tasks = ids
        .iter()
        .enumerate()
        .map(|(index, uid)| {
            let mut task = templates[index].clone();
            task.uid = uid.clone();
            task.title = format!("Workflow child {}", ["A", "B", "C", "D", "E"][index]);
            task.relevant_files = vec![format!("child-{index}.txt")];
            task.dependencies = match index {
                3 => vec![ids[0].clone(), ids[1].clone()],
                4 => vec![ids[2].clone(), ids[3].clone()],
                _ => vec![],
            };
            task
        })
        .collect();
    graph.validate().unwrap();
    serde_json::to_string(&graph).unwrap()
}

pub(super) fn child<'a>(docs: &'a [TaskDocument], name: &str) -> &'a TaskDocument {
    docs.iter()
        .find(|doc| doc.title.contains(&format!("Workflow child {name}")))
        .unwrap()
}

fn claim(
    store: &PlanningStore,
    doc: &TaskDocument,
) -> anyhow::Result<Option<feature::group::ChildSlot>> {
    let meta = doc.metadata.as_ref().unwrap();
    feature::group::claim(
        store,
        Some(&meta.uid),
        Some(meta),
        &crate::artifacts::task_docs::visible_content(&doc.text),
    )
}

pub(super) fn verify_slots(store: &PlanningStore, docs: &[TaskDocument]) {
    let slots = ["A", "B", "C"].map(|name| claim(store, child(docs, name)).unwrap().unwrap());
    assert!(
        claim(store, child(docs, "A"))
            .unwrap_err()
            .to_string()
            .contains("parallel limit")
    );
    drop(slots);
    for name in ["D", "E"] {
        assert!(
            claim(store, child(docs, name))
                .unwrap_err()
                .to_string()
                .contains("awaiting a verified head")
        );
    }
}

fn markers(repo: &Path) -> BTreeSet<String> {
    std::fs::read_dir(repo)
        .unwrap()
        .filter_map(|entry| {
            let name = entry.unwrap().file_name().into_string().ok()?;
            name.starts_with("child-marker-").then_some(name)
        })
        .collect()
}

pub(super) fn run_dependents(
    store: &PlanningStore,
    code: &Path,
    docs: &[TaskDocument],
    first: &Path,
    key: crate::core::executable_workflow::DefinitionKey,
    execution: uuid::Uuid,
) -> BTreeSet<String> {
    let a = markers(first);
    assert_eq!(a.len(), 1);
    let mut all = a.clone();
    let mut ab = a.clone();
    for name in ["B", "C", "D", "E"] {
        if name == "B" {
            assert!(claim(store, child(docs, "D")).is_err());
        }
        let doc = child(docs, name);
        if name == "D" {
            let metadata = doc.metadata.as_ref().unwrap();
            super::recovery::settle_real_child(
                store,
                key,
                execution,
                code,
                metadata,
                &crate::artifacts::task_docs::visible_content(&doc.text),
                false,
            );
        }
        let state =
            crate::core::implementation::run_generated_child(store, code, &doc.path).unwrap();
        let files = markers(&state.task_repository);
        let inherited: BTreeSet<_> = files.intersection(&all).cloned().collect();
        match name {
            "B" | "C" => assert!(inherited.is_empty()),
            "D" => {
                assert_eq!(inherited, ab);
            }
            _ => assert_eq!(inherited, all),
        }
        assert_eq!(files.difference(&all).count(), 1);
        if name == "B" {
            ab.extend(files.iter().cloned());
        }
        all.extend(files);
        assert_eq!(markers(first), a);
    }
    assert_eq!(all.len(), 5);
    all
}
