use super::super::{DefinitionKey, PlanningBinding, SourceFile};
use std::num::NonZeroU32;
use uuid::Uuid;

#[test]
fn phase_runs_use_the_approved_planning_identity_and_the_current_implementation() {
    let task = Uuid::new_v4();
    let planning = Uuid::new_v4();
    let implementation = Uuid::new_v4();
    let mut data = serde_json::json!({
        "execution": implementation,
        "stage": "implementation_planned",
    });
    let baseline: PlanningBinding = serde_json::from_value(data.clone()).unwrap();
    let plan_key = DefinitionKey {
        task_intent: task,
        phase: SourceFile::Planning,
        version: NonZeroU32::MIN,
    };
    let implementation_key = DefinitionKey {
        phase: SourceFile::Implementation,
        ..plan_key
    };
    assert_eq!(
        baseline.phase_run(task, SourceFile::Planning),
        (plan_key, implementation)
    );
    data["approved_planning_run"] = serde_json::json!({ "version": 3, "execution": planning });
    let revised: PlanningBinding = serde_json::from_value(data.clone()).unwrap();
    assert_eq!(
        revised.phase_run(task, SourceFile::Planning),
        (
            DefinitionKey {
                version: NonZeroU32::new(3).unwrap(),
                ..plan_key
            },
            planning,
        )
    );
    assert_eq!(
        revised.phase_run(task, SourceFile::Implementation),
        (implementation_key, implementation)
    );
    let replacement = Uuid::new_v4();
    let version = NonZeroU32::new(2).unwrap();
    let mut replaced = serde_json::to_value(&revised).unwrap();
    replaced["execution"] = serde_json::json!(replacement);
    replaced["implementation_migration"] = serde_json::json!({
        "version": version,
        "predecessor": { "version": 1, "execution": implementation },
        "proposal_sha256": "a".repeat(64)
    });
    let restored: PlanningBinding = serde_json::from_value(replaced).unwrap();
    assert_eq!(
        restored.phase_run(task, SourceFile::Planning),
        revised.phase_run(task, SourceFile::Planning)
    );
    assert_eq!(
        restored.phase_run(task, SourceFile::Implementation),
        (
            DefinitionKey {
                version,
                ..implementation_key
            },
            replacement
        )
    );

    let pending = Uuid::new_v4();
    data["pending_planning_run"] = serde_json::json!({ "version": 4, "execution": pending });
    let planning_replacement: PlanningBinding = serde_json::from_value(data).unwrap();
    assert_eq!(
        planning_replacement.approved_plan_run(),
        revised.approved_plan_run()
    );
    assert_eq!(
        planning_replacement.phase_run(task, SourceFile::Planning),
        (
            DefinitionKey {
                version: 4.try_into().unwrap(),
                ..plan_key
            },
            pending
        )
    );
    assert_eq!(
        planning_replacement.phase_run(task, SourceFile::Implementation),
        (implementation_key, implementation)
    );
}
