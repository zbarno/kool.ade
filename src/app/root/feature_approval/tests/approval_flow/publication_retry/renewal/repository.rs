use super::*;

pub(super) fn initialize_origin(
    app: &mut crate::app::root::KooladeApp,
    root: &std::path::Path,
) -> crate::core::published_specs::PublishedSpecPin {
    let origin = root.join("synthetic-origin.git");
    git(root, &["init", "--bare", origin.to_str().unwrap()]);
    git(
        root,
        &[
            "--git-dir",
            origin.to_str().unwrap(),
            "symbolic-ref",
            "HEAD",
            "refs/heads/main",
        ],
    );
    git(root, &["remote", "add", "origin", origin.to_str().unwrap()]);
    git(root, &["push", "--set-upstream", "origin", "main"]);
    git(root, &["fetch", "origin"]);
    git(root, &["remote", "set-head", "origin", "main"]);
    let Screen::Connected(project) = &mut app.screen else {
        panic!()
    };
    project.state.resync().unwrap();
    let pin = project.state.published_spec_pin.clone().unwrap();
    assert_eq!(pin.reference, "refs/remotes/origin/main");
    pin
}

pub(super) fn push_and_fetch(root: &std::path::Path) {
    git(root, &["push", "origin", "main"]);
    git(root, &["fetch", "origin"]);
}

fn git(root: &std::path::Path, args: &[&str]) {
    assert!(
        std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .status()
            .unwrap()
            .success(),
        "synthetic Git setup command failed: git {args:?}"
    );
}
