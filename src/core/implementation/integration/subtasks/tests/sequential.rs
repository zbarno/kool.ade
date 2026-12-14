use super::*;

/// Production boundary: parent integration uses each dependent's private,
/// validated sibling integration head as Git's merge base. A unit test cannot
/// establish Git's three-way tree behavior for overlapping edits. External
/// dependency: Git executable only; setup cost: three temporary repositories.
#[test]
fn dependent_squash_uses_its_validated_integration_head_without_checkout_mutation_on_conflict() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let parent = root.join("parent");
    let a = root.join("a");
    let b = root.join("b");
    fs::create_dir(&parent).unwrap();
    git(&parent, &["init", "--quiet", "--initial-branch=main"]);
    configure(&parent);
    fs::write(parent.join("shared.txt"), "base\n").unwrap();
    git(&parent, &["add", "shared.txt"]);
    git(&parent, &["commit", "--quiet", "-m", "base"]);
    let base = git(&parent, &["rev-parse", "HEAD"]);
    git(
        root,
        &[
            "clone",
            "--quiet",
            parent.to_str().unwrap(),
            a.to_str().unwrap(),
        ],
    );
    configure(&a);
    fs::write(a.join("shared.txt"), "A\n").unwrap();
    git(&a, &["add", "shared.txt"]);
    git(&a, &["commit", "--quiet", "-m", "A"]);
    let a_head = git(&a, &["rev-parse", "HEAD"]);
    let runner = test_runner();
    let a_uid = "11111111-1111-4111-8111-111111111111";
    let b_uid = "22222222-2222-4222-8222-222222222222";
    git::squash_reviewed_child(&parent, a.to_str().unwrap(), a_uid, "A", &a_head, &runner).unwrap();
    let seed = git(&parent, &["rev-parse", "HEAD"]);
    git(
        root,
        &[
            "clone",
            "--quiet",
            parent.to_str().unwrap(),
            b.to_str().unwrap(),
        ],
    );
    configure(&b);
    fs::write(b.join("shared.txt"), "B after A\n").unwrap();
    git(&b, &["add", "shared.txt"]);
    git(&b, &["commit", "--quiet", "-m", "B"]);
    let b_head = git(&b, &["rev-parse", "HEAD"]);
    assert!(
        git::validate_receipt_binding(
            &b,
            &base,
            &base,
            &seed,
            &b_head,
            &[IntegratedSubtask {
                task_uid: a_uid.to_owned(),
                reviewed_head_sha: a_head.clone()
            }],
            &runner,
        )
        .is_ok()
    );
    let before = git(&parent, &["rev-parse", "HEAD"]);
    let candidate = git::squash_reviewed_child_from_base(
        &parent,
        b.to_str().unwrap(),
        &git::ReviewedMerge {
            task_uid: b_uid,
            display_id: "B",
            reviewed_head: &b_head,
            dependency_head: &seed,
            current: &before,
        },
        &runner,
    )
    .unwrap();
    assert_eq!(git(&parent, &["rev-parse", "HEAD"]), before);
    git(
        &parent,
        &["merge", "--ff-only", "--no-overwrite-ignore", &candidate],
    );
    assert_eq!(
        fs::read_to_string(parent.join("shared.txt")).unwrap(),
        "B after A\n"
    );
    let expected = vec![
        IntegratedSubtask {
            task_uid: a_uid.to_owned(),
            reviewed_head_sha: a_head.clone(),
        },
        IntegratedSubtask {
            task_uid: b_uid.to_owned(),
            reviewed_head_sha: b_head.clone(),
        },
    ];
    assert_eq!(
        git::integrated_children(&parent, &base, "HEAD", &expected, &runner)
            .unwrap()
            .len(),
        2
    );

    fs::write(parent.join("shared.txt"), "parent edit\n").unwrap();
    git(
        &parent,
        &["commit", "--quiet", "-am", "independent parent edit"],
    );
    let conflicted_head = git(&parent, &["rev-parse", "HEAD"]);
    assert!(
        git::squash_reviewed_child_from_base(
            &parent,
            b.to_str().unwrap(),
            &git::ReviewedMerge {
                task_uid: b_uid,
                display_id: "B",
                reviewed_head: &b_head,
                dependency_head: &seed,
                current: &conflicted_head
            },
            &runner
        )
        .is_err()
    );
    assert_eq!(git(&parent, &["rev-parse", "HEAD"]), conflicted_head);
    assert_eq!(
        fs::read_to_string(parent.join("shared.txt")).unwrap(),
        "parent edit\n"
    );
}

/// Production boundary: dependency seeding combines independently reviewed Git
/// heads using receipt-derived merge bases, including a reversed direct-dependency
/// list. Metadata-only tests cannot prove the three-way tree for same-line edits.
/// External dependency: Git executable only; setup cost: four temporary repositories.
#[test]
fn dependent_seed_uses_topological_receipt_bases_for_overlapping_edits() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let parent = root.join("parent");
    let a = root.join("a");
    let b = root.join("b");
    fs::create_dir(&parent).unwrap();
    git(&parent, &["init", "--quiet", "--initial-branch=main"]);
    configure(&parent);
    fs::write(parent.join("shared.txt"), "base\n").unwrap();
    git(&parent, &["add", "shared.txt"]);
    git(&parent, &["commit", "--quiet", "-m", "base"]);
    let base = git(&parent, &["rev-parse", "HEAD"]);
    git(
        root,
        &[
            "clone",
            "--quiet",
            parent.to_str().unwrap(),
            a.to_str().unwrap(),
        ],
    );
    configure(&a);
    fs::write(a.join("shared.txt"), "A reviewed\n").unwrap();
    git(&a, &["commit", "--quiet", "-am", "A reviewed edit"]);
    let a_head = git(&a, &["rev-parse", "HEAD"]);
    let runner = test_runner();
    let a_uid = "11111111-1111-4111-8111-111111111111";
    let b_uid = "22222222-2222-4222-8222-222222222222";
    git::squash_reviewed_child(&parent, a.to_str().unwrap(), a_uid, "A", &a_head, &runner).unwrap();
    let a_seed = git(&parent, &["rev-parse", "HEAD"]);
    git(
        root,
        &[
            "clone",
            "--quiet",
            parent.to_str().unwrap(),
            b.to_str().unwrap(),
        ],
    );
    configure(&b);
    fs::write(b.join("shared.txt"), "B reviewed after A\n").unwrap();
    git(&b, &["commit", "--quiet", "-am", "B reviewed edit"]);
    let b_head = git(&b, &["rev-parse", "HEAD"]);

    // The declared direct list is intentionally reversed: B depends on A.
    let reversed = [(b_uid, &b, &b_head, &a_seed), (a_uid, &a, &a_head, &base)];
    let graph = vec![
        (b_uid.to_owned(), vec![a_uid.to_owned()]),
        (a_uid.to_owned(), Vec::new()),
    ];
    let order = super::super::dependencies::dependency_order(&graph).unwrap();
    assert_eq!(order, [1, 0]);
    assert!(
        super::super::validation::select_dependency_merge_base(
            &[
                a_uid.to_owned(),
                "33333333-3333-4333-8333-333333333333".to_owned()
            ],
            &[a_uid.to_owned()].into_iter().collect(),
            &base,
            || Ok(a_seed.clone()),
        )
        .is_err()
    );
    let topological = order.into_iter().map(|index| reversed[index]);
    let original = git(&parent, &["rev-parse", "HEAD"]);
    let mut candidate = original.clone();
    for (uid, repo, reviewed, merge_base) in topological {
        let prerequisites = if uid == b_uid {
            vec![a_uid.to_owned()]
        } else {
            Vec::new()
        };
        let direct = [a_uid.to_owned(), b_uid.to_owned()]
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>();
        let selected_base = super::super::validation::select_dependency_merge_base(
            &prerequisites,
            &direct,
            &base,
            || Ok(merge_base.clone()),
        )
        .unwrap();
        candidate = git::squash_reviewed_child_from_base(
            &parent,
            repo.to_str().unwrap(),
            &git::ReviewedMerge {
                task_uid: uid,
                display_id: uid,
                reviewed_head: reviewed,
                dependency_head: &selected_base,
                current: &candidate,
            },
            &runner,
        )
        .unwrap();
    }
    assert_eq!(git(&parent, &["rev-parse", "HEAD"]), original);
    git(
        &parent,
        &["merge", "--ff-only", "--no-overwrite-ignore", &candidate],
    );
    assert_eq!(
        fs::read_to_string(parent.join("shared.txt")).unwrap(),
        "B reviewed after A\n"
    );

    // A task depending only on B uses B's cumulative seed; its diff remains
    // B-only when replayed onto the approved base.
    let b_only = root.join("b-only");
    git(
        root,
        &[
            "clone",
            "--quiet",
            parent.to_str().unwrap(),
            b_only.to_str().unwrap(),
        ],
    );
    configure(&b_only);
    git(&b_only, &["reset", "--quiet", "--hard", &base]);
    let b_only_direct = [b_uid.to_owned()]
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    let selected_b_only_base = super::super::validation::select_dependency_merge_base(
        &[a_uid.to_owned()],
        &b_only_direct,
        &base,
        || panic!("receipt base must not be selected without direct prerequisite overlap"),
    )
    .unwrap();
    assert_eq!(selected_b_only_base, base);
    let b_only_head = git::squash_reviewed_child_from_base(
        &b_only,
        b.to_str().unwrap(),
        &git::ReviewedMerge {
            task_uid: b_uid,
            display_id: "B",
            reviewed_head: &b_head,
            dependency_head: &selected_b_only_base,
            current: &base,
        },
        &runner,
    )
    .unwrap();
    git(
        &b_only,
        &["merge", "--ff-only", "--no-overwrite-ignore", &b_only_head],
    );
    assert_eq!(
        fs::read_to_string(b_only.join("shared.txt")).unwrap(),
        "B reviewed after A\n"
    );
}
