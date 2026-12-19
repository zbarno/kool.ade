use super::*;

#[test]
fn nested_alias_proof_requires_exactly_four_generations_on_one_owner_and_cycle() {
    let task = task();
    let (root, grants) = grant_generations(&task, 4);
    validate_grant_generations_for_owner(
        std::slice::from_ref(&root),
        &task,
        &[&grants[3], &grants[2], &grants[1], &grants[0]],
        Some(&root.uid),
        true,
    )
    .unwrap();
    assert!(
        validate_grant_generations_for_owner(
            std::slice::from_ref(&root),
            &task,
            &[&grants[2], &grants[1], &grants[0]],
            Some(&root.uid),
            true,
        )
        .is_err()
    );
    assert!(
        validate_grant_generations_for_owner(
            std::slice::from_ref(&root),
            &task,
            &[&grants[3], &grants[2], &grants[1], &grants[0]],
            Some(&root.uid),
            false,
        )
        .is_err()
    );

    let (mut moved_root, moved_grants) = grant_generations(&task, 4);
    let mut moved = moved_root.task_decisions.remove(0);
    let moved_root_uid = id();
    let moved_cycle_uid = id();
    moved.task_intent_uid = moved_root_uid.clone();
    moved.task_intent_cycle_uid = Some(moved_cycle_uid.clone());
    moved.authorization_receipt.task_intent_uid = moved_root_uid.clone();
    let mut other_root = new_root(&task, &moved_root_uid, &moved_cycle_uid);
    other_root.task_decisions.push(moved);
    assert!(
        validate_grant_generations_for_owner(
            &[moved_root, other_root],
            &task,
            &[
                &moved_grants[3],
                &moved_grants[2],
                &moved_grants[1],
                &moved_grants[0],
            ],
            None,
            true,
        )
        .is_err()
    );
}
