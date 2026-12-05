//! Resolve the native task gates represented by the workflow's frozen publication preview.
use super::*;
use crate::core::{executable_workflow::ChildState, lifecycle::PrPublicationScopeV1};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PublicationCandidate {
    pub work_item: Uuid,
    pub preview: String,
    pub public_title: String,
    pub node: String,
    pub repository_identity: String,
    pub hosted_repository: String,
    pub scope: PrPublicationScopeV1,
}

pub(crate) fn publication_scope(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    subject: &str,
) -> anyhow::Result<PublicationCandidate> {
    let input = dispatch::checked_input(store, key, execution)?;
    let work = crate::core::planning_work::load_one(store, key.task_intent)?;
    anyhow::ensure!(work.planning_workflow.as_ref().is_some_and(|binding|binding.execution==execution
        && matches!(&binding.stage,super::super::super::PlanningStage::AwaitingPublication{subject:expected} | super::super::super::PlanningStage::PublicationPending{subject:expected,..} if expected==subject)),
        "this pull request preview is no longer current");
    let definition = StoredDefinition::load_for_execution(store, key)?;
    let events = WorkflowJournal::open(store, key, execution)?.read()?;
    let view =
        ExecutionView::replay(&definition.graph, execution, &events).map_err(anyhow::Error::msg)?;
    let node = events
        .iter()
        .rev()
        .find_map(|event| match &event.transition {
            Transition::PublicationPrepared {
                node,
                subject: frozen,
                ..
            } if frozen == subject => Some(node),
            _ => None,
        })
        .ok_or_else(|| anyhow::anyhow!("publication preview lacks a recorded scope"))?;
    anyhow::ensure!(
        view.control.allows_dispatch()
            && view.waiting_for.get(node).map(String::as_str) == Some(subject),
        "publication node is no longer awaiting authorization"
    );
    let bytes = artifacts::read(
        store,
        &format!(
            "{}/results/{execution}/{node}/publication-input.json",
            key.directory()
        ),
    )?;
    anyhow::ensure!(
        format!("{:x}", Sha256::digest(&bytes)) == subject,
        "the saved publication scope changed"
    );
    let candidate: serde_json::Value = serde_json::from_slice(&bytes)?;
    let recorded_intent: crate::core::git_intent::GitIntentV1 =
        serde_json::from_value(candidate["git_intent"].clone())?;
    anyhow::ensure!(
        candidate["schema_version"] == 1
            && candidate["plan"] == input.snapshot.content_hash
            && recorded_intent == input.git_intent
            && candidate["execution"] == execution.to_string()
            && candidate["feature"] == input.snapshot.feature_uid
            && candidate["project"] == store.project_id.to_string()
            && candidate["task"] == key.task_intent.to_string()
            && candidate["graph"] == definition.graph.digest()
            && candidate["node"] == *node,
        "the publication preview does not match the assigned repository, feature or plan"
    );
    let [(group, digest)] = view.expanded_groups.iter().collect::<Vec<_>>()[..] else {
        anyhow::bail!("publication requires a single reviewed task group")
    };
    let roster = group::members(store, key, execution, group, digest)?;
    let lifecycle = LifecycleStore::new(store);
    let feature = lifecycle.load_feature(&input.snapshot.feature_uid)?;
    let revision = lifecycle
        .load_spec_revision(&feature.feature_uid)?
        .ok_or_else(|| {
            anyhow::anyhow!("the published feature has no native specification revision")
        })?;
    anyhow::ensure!(
        candidate["spec_revision"].as_u64() == Some(revision.seq)
            && candidate["head"].as_str() == revision.implementation_head_sha.as_deref()
            && revision.reconciliation_status == SpecReconciliationStatusV1::Synchronized
            && revision.approved_target_hash.as_ref() == Some(&input.snapshot.content_hash),
        "the specification or reviewed integration changed after PR preparation"
    );
    let expected = feature.task_uids.iter().collect::<BTreeSet<_>>();
    anyhow::ensure!(
        !expected.is_empty()
            && expected.len() == feature.task_uids.len()
            && expected == roster.keys().collect(),
        "the native task set differs from the reviewed integration"
    );
    let evidence = crate::core::implementation::completed_task_evidence(
        &lifecycle,
        &feature.feature_uid,
        &feature.task_uids,
    )?;
    for task in &evidence {
        let current = lifecycle.load_task(&task.task_uid)?;
        let member = &roster[&task.task_uid];
        anyhow::ensure!(
            current.approved_plan_sha256 == input.snapshot.content_hash
                && current.parent_task_uid == member.parent
                && current.dependency_task_uids == member.dependencies,
            "task {} no longer belongs to its reviewed plan and group",
            task.task_uid
        );
        let key = (group.clone(), Uuid::parse_str(&task.task_uid)?);
        anyhow::ensure!(view.child_attempts.get(&key).is_some_and(|child|matches!(&child.state,ChildState::Verified(head) if head==&task.reviewed_head_sha)),
            "completed task {} no longer has its integrated reviewed head", task.task_uid);
    }
    lifecycle.ensure_product_specification_current(&feature.feature_uid)?;
    lifecycle.ensure_no_pending_spec_triggers(&feature.feature_uid)?;
    let field = |name: &str| -> anyhow::Result<String> {
        Ok(candidate[name]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("publication preview is missing {name}"))?
            .to_owned())
    };
    let scope = PrPublicationScopeV1 {
        schema_version: 1,
        publication_generation: 1,
        source_repository_id: recorded_intent.repository_id,
        source_sha: field("head")?,
        destination_branch: recorded_intent.destination_ref,
        implementation_branch: field("branch")?,
        expected_base_sha: field("destination_sha")?,
        reviewed_diff_hash: field("diff")?,
        included_task_uids: feature.task_uids.clone(),
        accepted_spec_revision: revision.seq,
        task_evidence: evidence,
    };
    scope
        .validate(&feature.task_uids)
        .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        scope.implementation_branch.starts_with("koolade/")
            && scope.implementation_branch != scope.destination_branch,
        "workflow publication requires a separate managed branch"
    );
    let expected_branch = format!(
        "koolade/{}",
        crate::core::implementation::key_for_ticket(&format!("workflow-{execution}"))
    );
    anyhow::ensure!(
        scope.implementation_branch == expected_branch,
        "preview refers to another workflow's branch"
    );
    Ok(PublicationCandidate {
        work_item: definition.graph.publication_work_item(execution, node),
        preview: subject.to_owned(),
        public_title: artifacts::proposed_title(&field("public_body")?)?,
        node: node.clone(),
        repository_identity: field("repository_identity")?,
        hosted_repository: candidate["hosted_repository"].as_str()
            .ok_or_else(|| anyhow::anyhow!("Configure the assigned repository's GitHub remote before authorizing publication"))?.to_owned(),
        scope,
    })
}
