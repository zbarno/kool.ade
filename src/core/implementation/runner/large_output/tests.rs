use super::*;
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc,
};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

struct TemporaryDirectory(PathBuf);

impl TemporaryDirectory {
    fn create() -> Self {
        let directory = std::env::temp_dir().join(format!(
            "koolade-large-output-test-{}-{}",
            std::process::id(),
            NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&directory).unwrap();
        Self(directory)
    }
}

impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn runner() -> Runner {
    let (progress, _) = mpsc::channel();
    Runner {
        gh: "gh".into(),
        runtime_config_source: None,
        deadline: std::time::Instant::now() + Duration::from_secs(10),
        cancel: Arc::new(AtomicBool::new(false)),
        progress,
        authorization_verifier: None,
    }
}

#[test]
fn bounded_git_output_never_writes_past_its_limit() {
    let directory = TemporaryDirectory::create();
    let output = directory.0.join("stdout");
    let error = runner()
        .git_to_file_bounded(
            Path::new(env!("CARGO_MANIFEST_DIR")),
            &["version"],
            &output,
            4,
        )
        .unwrap_err();
    assert!(error.to_string().contains("capture limit"));
    assert!(fs::metadata(output).unwrap().len() <= 4);
}

#[test]
fn bounded_git_output_keeps_complete_output_at_the_limit() {
    let directory = TemporaryDirectory::create();
    let output = directory.0.join("stdout");
    runner()
        .git_to_file_bounded(
            Path::new(env!("CARGO_MANIFEST_DIR")),
            &["rev-parse", "--is-inside-work-tree"],
            &output,
            5,
        )
        .unwrap();
    assert_eq!(fs::read(output).unwrap(), b"true\n");
}

#[test]
fn joining_before_receiving_preserves_the_capture_error() {
    let (sender, receiver) = mpsc::channel();
    let worker = thread::spawn(move || {
        sender
            .send(Err(anyhow::anyhow!("capture limit exceeded")))
            .unwrap();
    });
    let error = join_stdout_result(worker, &receiver).unwrap_err();
    assert!(error.to_string().contains("capture limit exceeded"));
}
