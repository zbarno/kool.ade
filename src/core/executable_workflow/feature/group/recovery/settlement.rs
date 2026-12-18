use super::*;

pub(crate) fn resolve_remote_failure(
    store: &PlanningStore,
    scope: &crate::persistence::telemetry::record::WorkflowChild,
    remote_execution: Uuid,
    proof_digest: &str,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        scope.project == store.project_id,
        "Recovery belongs to another project"
    );
    validate_scope_identity(store, scope)?;
    let _lock = lock_children(store, scope.definition, scope.execution)?;
    validate_settlement_authority(store, scope, remote_execution)?;
    let definition = StoredDefinition::load(store, scope.definition)?;
    let journal = WorkflowJournal::open(store, scope.definition, scope.execution)?;
    let events = journal.read()?;
    let view = ExecutionView::replay(&definition.graph, scope.execution, &events)
        .map_err(anyhow::Error::msg)?;
    let child = view
        .child_attempts
        .get(&(scope.group.clone(), scope.child))
        .ok_or_else(|| anyhow::anyhow!("remote failure resolution has no matching child"))?;
    if child.attempt != scope.attempt {
        anyhow::bail!("remote failure resolution belongs to a stale child attempt");
    }
    if matches!(
        &child.state,
        crate::core::executable_workflow::ChildState::RetryReady {
            execution,
            observed: crate::execution::contract::ExecutionLifecycleV1::Failed,
            ..
        } if *execution == remote_execution
    ) && view.control == crate::core::executable_workflow::RunControl::Running
    {
        anyhow::ensure!(
            events.iter().any(|event| matches!(
                &event.transition,
                Transition::ChildRemoteRecoveryResolved {
                    node,
                    task,
                    attempt,
                    remote_execution: resolved_execution,
                    state: crate::execution::contract::ExecutionLifecycleV1::Failed,
                    proof_digest: resolved_digest,
                } if node == &scope.group
                    && *task == scope.child
                    && *attempt == scope.attempt
                    && *resolved_execution == remote_execution
                    && resolved_digest.as_str() == proof_digest
            )),
            "repeated remote recovery does not match its durable proof digest"
        );
        return Ok(());
    }
    anyhow::ensure!(
        matches!(
            &child.state,
            crate::core::executable_workflow::ChildState::RemoteRecovery {
                execution,
                observed: Some(crate::execution::contract::ExecutionLifecycleV1::Failed),
            } if *execution == remote_execution
        ) && view.control == crate::core::executable_workflow::RunControl::Running,
        "remote failure resolution lacks the exact observed failed attempt"
    );
    journal.append(ObservedEvent {
        schema_version: 1,
        execution: scope.execution,
        graph_digest: definition.graph.digest().into(),
        sequence: events.len() as u64 + 1,
        observed_at: chrono::Utc::now(),
        transition: Transition::ChildRemoteRecoveryResolved {
            node: scope.group.clone(),
            task: scope.child,
            attempt: scope.attempt,
            remote_execution,
            state: crate::execution::contract::ExecutionLifecycleV1::Failed,
            proof_digest: proof_digest.to_owned(),
        },
    })?;
    Ok(())
}

fn validate_settlement_authority(
    store: &PlanningStore,
    scope: &crate::persistence::telemetry::record::WorkflowChild,
    remote_execution: Uuid,
) -> anyhow::Result<()> {
    super::super::ensure_parent_current(store, scope.definition.task_intent)?;
    let planning_uid = scope
        .planning_uid
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("workflow recovery lacks its planning document identity"))?;
    let cancelled = crate::persistence::cancelled_work::load(store)?;
    anyhow::ensure!(
        !crate::persistence::cancelled_work::workflow_child_is_cancelled(
            &cancelled,
            planning_uid,
            &scope.child.to_string(),
        ),
        "workflow child was cancelled"
    );
    let lifecycle = crate::core::lifecycle::LifecycleStore::new(store);
    let task = lifecycle.load_task(&scope.child.to_string())?;
    anyhow::ensure!(
        matches!(
            task.phase,
            crate::core::lifecycle::TaskPhase::Ready | crate::core::lifecycle::TaskPhase::Running
        ),
        "workflow child lifecycle task is no longer active"
    );
    let feature = lifecycle.load_feature(&task.feature_uid)?;
    anyhow::ensure!(
        feature.phase == crate::core::lifecycle::FeaturePhase::Executing,
        "workflow parent feature is no longer executing"
    );
    let input =
        super::super::super::implementation_input(store, scope.definition, scope.execution)?;
    anyhow::ensure!(
        task.approved_plan_sha256 == input.snapshot.content_hash
            && task.feature_uid == input.snapshot.feature_uid,
        "workflow child no longer matches its approved plan"
    );
    let definition = StoredDefinition::load_for_execution(store, scope.definition)?;
    let events = WorkflowJournal::open(store, scope.definition, scope.execution)?.read()?;
    let view = ExecutionView::replay(&definition.graph, scope.execution, &events)
        .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        view.control == crate::core::executable_workflow::RunControl::Running,
        "workflow is cancelled, paused, or superseded"
    );
    anyhow::ensure!(
        view.nodes.get(&scope.group) == Some(&NodeStatus::Running),
        "workflow task group is no longer active"
    );
    let node = definition
        .graph
        .nodes()
        .iter()
        .find(|node| node.node_id == scope.group && node.node_type == NodeType::TaskGroup)
        .ok_or_else(|| anyhow::anyhow!("workflow recovery task group is unavailable"))?;
    let source = node.arguments["task_source"]["node"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("workflow task group source is unavailable"))?;
    let digest = view
        .artifacts
        .get(source)
        .and_then(|artifact| artifact.get("task_graph_ref"))
        .ok_or_else(|| anyhow::anyhow!("workflow task graph evidence is unavailable"))?;
    anyhow::ensure!(
        view.expanded_groups.get(&scope.group) == Some(digest),
        "workflow task group expansion changed"
    );
    let roster = super::super::expansion::members(
        store,
        scope.definition,
        scope.execution,
        &scope.group,
        digest,
    )?;
    let member = roster
        .get(&scope.child.to_string())
        .filter(|member| member.planning_uid == planning_uid)
        .ok_or_else(|| anyhow::anyhow!("workflow child is absent from its approved group"))?;
    let child_start = events
        .iter()
        .position(|event| {
            matches!(
                &event.transition,
                Transition::ChildStarted { node, task, attempt }
                    if node == &scope.group && *task == scope.child && *attempt == scope.attempt
            )
        })
        .ok_or_else(|| anyhow::anyhow!("workflow child start evidence is unavailable"))?;
    let before_start =
        ExecutionView::replay(&definition.graph, scope.execution, &events[..child_start])
            .map_err(anyhow::Error::msg)?;
    for dependency in &member.dependencies {
        roster.get(dependency).ok_or_else(|| {
            anyhow::anyhow!("workflow prerequisite is outside its approved group")
        })?;
        let prerequisite_uid = Uuid::parse_str(dependency)?;
        let previous_head =
            super::super::slot::verified_head(&before_start, &scope.group, prerequisite_uid)
                .ok_or_else(|| {
                    anyhow::anyhow!("workflow prerequisite had no verified head at dispatch")
                })?;
        anyhow::ensure!(
            super::super::slot::verified_head(&view, &scope.group, prerequisite_uid)
                == Some(previous_head),
            "workflow prerequisite head changed since child dispatch"
        );
    }
    let child = view
        .child_attempts
        .get(&(scope.group.clone(), scope.child))
        .ok_or_else(|| anyhow::anyhow!("remote failure resolution has no matching child"))?;
    anyhow::ensure!(
        child.attempt == scope.attempt
            && matches!(
                &child.state,
                crate::core::executable_workflow::ChildState::RemoteRecovery { execution, .. }
                    | crate::core::executable_workflow::ChildState::RetryReady { execution, .. }
                    if *execution == remote_execution
            ),
        "remote failure resolution belongs to a replaced child attempt"
    );
    Ok(())
}

fn validate_scope_identity(
    store: &PlanningStore,
    scope: &crate::persistence::telemetry::record::WorkflowChild,
) -> anyhow::Result<()> {
    let planning_uid = scope
        .planning_uid
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("workflow recovery lacks its planning document identity"))?;
    let task =
        crate::core::lifecycle::LifecycleStore::new(store).load_task(&scope.child.to_string())?;
    anyhow::ensure!(
        task.planning_item_uid.as_deref() == Some(planning_uid),
        "workflow recovery planning and lifecycle identities do not resolve to one task"
    );
    Ok(())
}
