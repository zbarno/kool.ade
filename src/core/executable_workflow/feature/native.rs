//! Bind the reviewed workflow input to a private native Feature draft. The
//! native readiness, operator confirmation and reviewer records remain its gates.
pub(super) mod evidence;
use super::*;
use crate::artifacts::{planning_store::StoreError, product_docs};
use crate::domain::{ArtifactIdentity, ChangeMetadata, ChangeStatus};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PlanInvocation {
    pub run_id: Uuid,
    pub session_id: Uuid,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    schema_version: u32,
    project: Uuid,
    key: DefinitionKey,
    execution: Uuid,
    review_node: String,
    subject: String,
    feature_id: String,
    feature_uid: String,
    markdown_sha256: String,
}

pub struct NativeDraft {
    pub feature_id: String,
    pub feature_uid: String,
    pub markdown: String,
    pub revision: String,
}

pub fn bind_native_plan(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    review: &str,
    subject: &str,
    title: &str,
    expected_revision: &str,
) -> anyhow::Result<NativeDraft> {
    let definition = StoredDefinition::load(store, key)?;
    anyhow::ensure!(
        definition.graph.template() == "feature-planning-v1" && key.phase == SourceFile::Planning,
        "expected Feature planning definition"
    );
    definition
        .graph
        .validate_phase_contract(key.phase)
        .map_err(anyhow::Error::msg)?;
    let gate = definition
        .graph
        .nodes()
        .iter()
        .find(|n| n.node_id == review && n.node_type == NodeType::ReviewLoop)
        .ok_or_else(|| anyhow::anyhow!("missing independent review node"))?;
    let author = gate.arguments["subject"]["node"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("review has no bound plan"))?;
    let history = WorkflowJournal::open(store, key, execution)?.read()?;
    let view = ExecutionView::replay(&definition.graph, execution, &history)
        .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        view.waiting_for.get(review).map(String::as_str) == Some(subject),
        "native plan binding requires an active review of this artifact"
    );
    let plan = read_presentation(store, key, execution, author, subject)?;
    let path = format!("{}/native/{execution}/{review}.json", key.directory());
    let invocation: PlanInvocation = serde_json::from_slice(&store.read(format!(
        "{}/invocations/{execution}/{author}/1/identity.json",
        key.directory()
    ))?)?;
    anyhow::ensure!(
        !invocation.run_id.is_nil() && !invocation.session_id.is_nil(),
        "missing planning invocation provenance"
    );
    let observed = store.revision()?;
    anyhow::ensure!(
        observed == expected_revision,
        "planning state changed before native draft binding"
    );
    let (binding, markdown, revision) = match store.read(&path) {
        Ok(bytes) => {
            let b: Binding = serde_json::from_slice(&bytes)?;
            anyhow::ensure!(
                b.schema_version == 1
                    && b.project == store.project_id
                    && b.key == key
                    && b.execution == execution
                    && b.review_node == review
                    && b.subject == subject,
                "native draft binding no longer matches this review"
            );
            let markdown =
                product_docs::current_document(store, &format!("feature:{}", b.feature_id))?
                    .ok_or_else(|| anyhow::anyhow!("bound native Feature draft is unavailable"))?;
            anyhow::ensure!(
                format!("{:x}", Sha256::digest(markdown.as_bytes())) == b.markdown_sha256
                    && ChangeMetadata::require_markdown(&markdown)?.uid == b.feature_uid,
                "bound native Feature draft changed; reconcile its revision before review"
            );
            (b, markdown, observed)
        }
        Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            let feature_id = product_docs::next_feature_id_for_update(store)?;
            anyhow::ensure!(
                product_docs::valid_feature_id(&feature_id),
                "invalid allocated feature ID"
            );
            let logical_id = format!("feature:{feature_id}");
            anyhow::ensure!(
                product_docs::current_document(store, &logical_id)?.is_none(),
                "allocated feature ID is in use"
            );
            let markdown = native_markdown(&feature_id, title, &plan)?;
            let identity = ChangeMetadata::require_markdown(&markdown)?;
            let b = Binding {
                schema_version: 1,
                project: store.project_id,
                key,
                execution,
                review_node: review.into(),
                subject: subject.into(),
                feature_id,
                feature_uid: identity.uid,
                markdown_sha256: format!("{:x}", Sha256::digest(markdown.as_bytes())),
            };
            let mut changes = crate::core::apply::private_document_draft_changes(
                store,
                &[(logical_id, markdown.clone())],
            )?;
            changes.push((path, serde_json::to_vec(&b)?));
            changes.push(crate::core::lifecycle::plan_snapshot::prepare_task_goal(
                store,
                key.task_intent,
                &b.feature_uid,
                title,
            )?);
            let contract = crate::core::workflow::feature_contract(&markdown);
            let provenance = crate::core::lifecycle::plan_snapshot::PlanAuthorProvenanceV1 {
                feature_uid: b.feature_uid.clone(),
                approval_contract_sha256: format!("{:x}", Sha256::digest(contract.as_bytes())),
                author_run_id: invocation.run_id.to_string(),
                author_session_id: invocation.session_id.to_string(),
            };
            let (check, author_bytes) =
                crate::core::lifecycle::plan_snapshot::prepare_author_record(store, &provenance)?;
            anyhow::ensure!(
                check.expected_revision == 0,
                "Feature author identity already exists"
            );
            changes.push((check.path.clone(), author_bytes));
            let (_, revision) = store.transaction_with_revision_and_record_revisions(
                &changes,
                Some(expected_revision),
                &[check],
            )?;
            (b, markdown, revision)
        }
        Err(error) => return Err(error.into()),
    };
    Ok(NativeDraft {
        feature_id: binding.feature_id,
        feature_uid: binding.feature_uid,
        markdown,
        revision,
    })
}

fn native_markdown(id: &str, title: &str, plan: &str) -> anyhow::Result<String> {
    anyhow::ensure!(
        !plan.contains("<!--") && !title.contains("<!--"),
        "generated plan contains reserved metadata"
    );
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let body = format!(
        "# {id}: {}\n\n{}",
        crate::core::context_build::clip(&title, 96),
        plan.trim()
    );
    crate::core::specification::validate_unadopted_feature(id, &body)?;
    let identified =
        product_docs::identity::preserve_feature_identity_with_previous(None, id, &body)?;
    let identity = ArtifactIdentity::from_markdown(&identified)?
        .ok_or_else(|| anyhow::anyhow!("missing new Feature identity"))?;
    ChangeMetadata::write_markdown(&identified, &identity, ChangeStatus::Draft)
}
