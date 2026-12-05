use super::Schedule;
use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::Path,
};

const LIMIT: u64 = 512 * 1024;

fn path() -> std::path::PathBuf {
    crate::persistence::harness_settings::settings_path().with_file_name("model-prices.json")
}

pub fn load() -> anyhow::Result<Schedule> {
    read(&path())
}

fn read(path: &Path) -> anyhow::Result<Schedule> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Schedule::default()),
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() as u64 <= LIMIT,
        "Model prices exceed the size limit"
    );
    let schedule: Schedule = serde_json::from_slice(&bytes)?;
    schedule.validate()?;
    Ok(schedule)
}

/// Two open settings pages cannot silently overwrite each other's changes.
pub fn replace(expected: &str, schedule: &Schedule) -> anyhow::Result<()> {
    schedule.validate()?;
    let path = path();
    std::fs::create_dir_all(path.parent().expect("settings directory"))?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("lock"))?;
    lock.lock()?;
    anyhow::ensure!(
        read(&path)?.revision() == expected,
        "Model prices changed. Reload before saving."
    );
    let serialized = serde_json::to_string_pretty(&schedule)?;
    anyhow::ensure!(
        serialized.len() as u64 <= LIMIT,
        "Model prices exceed the size limit"
    );
    crate::artifacts::atomic_write(&path, &serialized)?;
    Ok(())
}
