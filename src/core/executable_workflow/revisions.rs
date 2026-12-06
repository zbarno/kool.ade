//! Immutable definition and journal discovery for the read-only revision browser.
use super::DefinitionKey;
use crate::artifacts::planning_store::PlanningStore;
use std::{io, num::NonZeroU32, path::Path};
use uuid::Uuid;

mod approval;
pub mod diff;
#[cfg(target_os = "linux")]
pub(crate) mod generation;
#[cfg(target_os = "linux")]
pub(crate) mod replan;
pub use approval::RevisionPreview;
#[cfg(target_os = "linux")]
pub(crate) use approval::approve;
pub(crate) use approval::preview;
pub(super) mod migration;
#[cfg(target_os = "linux")]
pub(crate) mod recovery;

pub fn versions(store: &PlanningStore, key: DefinitionKey) -> anyhow::Result<Vec<NonZeroU32>> {
    let directory = key.directory();
    let phase = Path::new(&directory).parent().expect("version directory");
    let mut versions = Vec::new();
    for name in directories(store, phase)? {
        if let Ok(version) = name.parse::<NonZeroU32>() {
            if version.to_string() != name {
                continue;
            }
            let file = store.resolve(&phase.join(&name).join("definition.json"))?;
            match std::fs::metadata(file) {
                Ok(metadata) if metadata.is_file() => versions.push(version),
                Ok(_) => anyhow::bail!("invalid workflow definition file"),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    versions.sort_unstable();
    Ok(versions)
}

pub fn executions(store: &PlanningStore, key: DefinitionKey) -> anyhow::Result<Vec<Uuid>> {
    let directory = Path::new(&key.directory()).join("executions");
    let mut runs = Vec::new();
    for name in directories(store, &directory)? {
        if let Ok(id) = Uuid::parse_str(&name)
            && id.to_string() == name
        {
            runs.push(id);
        }
    }
    runs.sort_unstable();
    Ok(runs)
}

fn directories(store: &PlanningStore, relative: &Path) -> anyhow::Result<Vec<String>> {
    let entries = match std::fs::read_dir(store.resolve(relative)?) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry?;
        let kind = entry.file_type()?;
        anyhow::ensure!(!kind.is_symlink(), "unexpected link in workflow history");
        if kind.is_dir()
            && let Ok(name) = entry.file_name().into_string()
        {
            names.push(name);
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests;
