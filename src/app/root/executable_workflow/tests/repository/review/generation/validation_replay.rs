use super::*;
use crate::core::executable_workflow::ObservedEvent;

pub(super) fn verify_unknown_result(
    store: &crate::artifacts::planning_store::PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    checked: &[ObservedEvent],
) {
    // Replay the same real integration history with a lost worker response.
    // The inspector must retain the uncertain result without unlocking review.
    let mut uncertain = checked.to_vec();
    let Transition::ValidationChecked {
        node: id,
        subject,
        digest: hash,
        ..
    } = uncertain.last().unwrap().transition.clone()
    else {
        unreachable!()
    };
    uncertain.last_mut().unwrap().transition = Transition::ValidationOutcomeUnknown {
        node: id.clone(),
        subject,
        digest: hash.clone(),
    };
    let definition = crate::core::executable_workflow::StoredDefinition::load(store, key).unwrap();
    let replay = crate::core::executable_workflow::ExecutionView::replay(
        &definition.graph,
        execution,
        &uncertain,
    )
    .unwrap();
    assert_eq!(
        replay.nodes[&id],
        crate::core::executable_workflow::NodeStatus::Waiting
    );
    assert_eq!(replay.artifacts[&id]["unknown_validation_ref"], hash);
    assert!(!replay.artifacts[&id].contains_key("validated_work_ref"));
}
