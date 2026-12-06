pub(super) mod attempt_evidence;
mod validation;
use super::*;
use sha2::{Digest, Sha256};
use std::io::Read;
#[cfg(target_os = "linux")]
pub(super) use validation::verified_log_path;

pub(super) const MAX_BYTES: usize = 2 * 1024 * 1024;

/// The first nonempty heading or line is already included in every saved PR proposal.
pub(super) fn proposed_title(body: &str) -> anyhow::Result<String> {
    let first = body
        .lines()
        .map(|line| line.trim().trim_start_matches('#').trim())
        .find(|line| !line.is_empty())
        .ok_or_else(|| anyhow::anyhow!("PR proposal has no title"))?;
    Ok(first.chars().take(120).collect())
}

fn path(key: DefinitionKey, execution: Uuid, node: &str) -> String {
    format!(
        "{}/results/{execution}/{node}/artifact_ref.json",
        key.directory()
    )
}

pub(super) fn read(store: &PlanningStore, path: &str) -> anyhow::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(store.resolve(std::path::Path::new(path))?)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= MAX_BYTES, "workflow artifact exceeds limit");
    Ok(bytes)
}

impl Assignment {
    pub(super) fn result_path(&self, node: &str) -> String {
        path(self.key, self.execution, node)
    }
    pub(super) fn read_output(&self, node: &str) -> anyhow::Result<Vec<u8>> {
        read(&self.store, &self.result_path(node))
    }
}

pub fn read_presentation(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    node: &str,
    digest: &str,
) -> anyhow::Result<String> {
    let definition = StoredDefinition::load(store, key)?;
    let producer = definition
        .graph
        .nodes()
        .iter()
        .find(|n| n.node_id == node)
        .ok_or_else(|| anyhow::anyhow!("unknown planning node"))?;
    let events = WorkflowJournal::open(store, key, execution)?.read()?;
    if key.phase == SourceFile::Implementation {
        #[cfg(target_os="linux")]
        if events.iter().any(|e| matches!(&e.transition,Transition::RuntimeArtifactsVerified{node:n,request,..} if n==node && request==digest)) {
            let request=super::qa::recipes::read_request(store,key,execution,node,digest)?;
            return Ok(format!("Runtime QA request {}\nReviewed revision {}\nApproved criteria\n{}",request.qa_run_id,request.code_head_sha,request.acceptance_criteria.join("\n")));
        }
        if let Some(sequence) = events.iter().find_map(|e| match &e.transition {
            Transition::SpecificationReconciled {
                node: n,
                digest: sha,
                sequence,
                ..
            } if n == node && sha == digest => Some(sequence),
            _ => None,
        }) {
            let bytes = read(
                store,
                &format!(
                    "{}/results/{execution}/{node}/spec_result-{sequence}.json",
                    key.directory()
                ),
            )?;
            anyhow::ensure!(
                format!("{:x}", Sha256::digest(&bytes)) == digest,
                "specification reconciliation evidence changed"
            );
            let evidence: serde_json::Value = serde_json::from_slice(&bytes)?;
            let revision: crate::core::lifecycle::SpecRevisionV1 =
                serde_json::from_value(evidence["revision"].clone())?;
            return Ok(format!(
                "Feature specification revision {}\nReviewed commit {}\nReconciliation {:?}\n{}",
                revision.seq,
                revision
                    .implementation_head_sha
                    .as_deref()
                    .unwrap_or_default(),
                revision.reconciliation_status,
                revision.outcome_reason.as_deref().unwrap_or_default()
            ));
        }
        let output = events
            .iter()
            .find_map(|e| match &e.transition {
                Transition::PullRequestOpened {
                    node: id, result, ..
                } if id == node && result == digest => Some("pull_request_ref"),
                Transition::PublicationPrepared {
                    node: id, subject, ..
                } if id == node && subject == digest => Some("publication-input"),
                Transition::HostedChecksObserved {
                    node: n,
                    digest: hash,
                    ..
                } if n == node && hash == digest => Some("hosted_checks_ref"),
                Transition::RuntimeQaReported {
                    node: n,
                    digest: hash,
                    ..
                } if n == node && hash == digest => Some("qa_report"),
                Transition::RuntimeArtifactsVerified {
                    node: n,
                    digest: hash,
                    ..
                } if n == node && hash == digest => Some("runtime_artifacts_ref"),
                Transition::RuntimeQaAssigned {
                    node: n,
                    digest: hash,
                    ..
                } if n == node && hash == digest => Some("qa_assignment_ref"),
                Transition::IntegrationReviewed {
                    node: n,
                    digest: hash,
                    ..
                } if n == node && hash == digest => Some("review_result"),
                Transition::ValidationOutcomeUnknown {
                    node: n,
                    digest: hash,
                    ..
                }
                | Transition::ValidationChecked {
                    node: n,
                    digest: hash,
                    ..
                } if n == node && hash == digest => Some("validation_result"),
                Transition::GroupIntegrated {
                    node: n,
                    digest: hash,
                    ..
                } if n == node && hash == digest => Some("merged_work_ref"),
                Transition::WorkspacePrepared {
                    node: n,
                    digest: hash,
                } if n == node && hash == digest => Some("workspace_ref"),
                Transition::TaskGraphProduced {
                    node: n,
                    digest: hash,
                } if n == node && hash == digest => Some("task_graph_ref"),
                _ => None,
            })
            .ok_or_else(|| {
                anyhow::anyhow!("implementation output is not recorded for this node")
            })?;
        if output == "validation_result" {
            return validation::history(store, key, execution, node, digest, &events);
        }
        let file = if output == "review_result" {
            "attempt-1/result.json".to_owned()
        } else if output == "qa_assignment_ref" {
            "assignment.json".to_owned()
        } else {
            format!("{output}.json")
        };
        let directory = format!("{}/results/{execution}/{node}", key.directory());
        let bytes = if output == "qa_report" {
            attempt_evidence::read(store, &directory, output, digest)?
        } else {
            read(store, &format!("{directory}/{file}"))?
        };
        anyhow::ensure!(
            format!("{:x}", Sha256::digest(&bytes)) == digest,
            "recorded implementation evidence changed"
        );
        let body: serde_json::Value = serde_json::from_slice(&bytes)?;
        let field = |name: &str| {
            body[name]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing implementation evidence field"))
        };
        if output == "hosted_checks_ref" {
            use crate::core::implementation::WorkflowCheckState::*;
            let observation: crate::core::implementation::WorkflowCheckObservation =
                serde_json::from_value(body)?;
            return Ok(match observation.state {
                Unknown => "Hosted checks could not be verified for this publication",
                Pending => "Hosted checks were pending when observed",
                Failed => "GitHub reported one or more unsuccessful checks",
                ReportedPassing => {
                    "GitHub reported passing checks for the reviewed head and destination"
                }
            }
            .to_owned());
        }
        if output == "pull_request_ref" {
            return Ok(format!(
                "Open pull request {}\nRepository {}\nReviewed commit {}\nDestination commit {}",
                field("url")?,
                field("repository")?,
                field("head")?,
                field("base")?
            ));
        }
        if output == "publication-input" {
            let intent: crate::core::git_intent::GitIntentV1 =
                serde_json::from_value(body["git_intent"].clone())?;
            intent.validate()?;
            let files: Vec<String> = serde_json::from_value(body["files"].clone())?;
            let commits: Vec<String> = serde_json::from_value(body["commits"].clone())?;
            return Ok(format!(
                "Pull request preparation for {}\n{} → {}\nDestination commit {}\nReviewed commit {}\nApproved specification revision {}\nPull request title {}\nCommits\n{}\nChanged files\n{}\n\nProposed pull request body\n{}",
                body["hosted_repository"]
                    .as_str()
                    .unwrap_or(&intent.repository_id),
                field("branch")?,
                intent.destination_ref,
                body["destination_sha"].as_str().unwrap_or("unrecorded"),
                field("head")?,
                body["spec_revision"],
                proposed_title(field("public_body")?)?,
                commits.join("\n"),
                files.join("\n"),
                field("public_body")?
            ));
        }
        if output == "qa_report" {
            return Ok(format!(
                "Runtime QA {} for {}\nOutcome {}\nEvidence {}",
                field("run")?,
                field("code")?,
                field("outcome")?,
                field("evidence")?
            ));
        }
        if output == "runtime_artifacts_ref" {
            return Ok(format!(
                "Verified runtime artifacts for {} at {}\nArtifact snapshot {}\nStartup receipt {}",
                field("target")?,
                field("head")?,
                field("snapshot_sha256")?,
                body["start"]["receipt_id"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("missing startup receipt"))?
            ));
        }
        if output == "qa_assignment_ref" {
            return Ok(format!(
                "Runtime QA assignment {}\nReviewed revision {}\nApproved plan {}\nAcceptance criteria\n{}",
                field("operation")?,
                field("head")?,
                field("plan")?,
                body["acceptance_criteria"]
                    .as_array()
                    .ok_or_else(|| anyhow::anyhow!("missing acceptance criteria"))?
                    .iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            ));
        }
        if output == "review_result" {
            let mut lines = vec![format!(
                "Independent review of integrated revision {}",
                field("head")?
            )];
            lines.push(format!("Review session {}", field("reviewer_session")?));
            for finding in body["verdict"]["findings"].as_array().into_iter().flatten() {
                if let Some(summary) = finding["proposed_correction"].as_str() {
                    lines.push(summary.to_owned());
                }
            }
            return Ok(lines.join("\n"));
        }
        if output == "merged_work_ref" {
            return Ok(format!(
                "Reviewed integration commit {}\nApproved base {}",
                field("commit")?,
                field("base")?
            ));
        }
        if output == "task_graph_ref" {
            let count = body["tasks"]
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("missing task graph"))?
                .len();
            let mut summary = format!(
                "Task batch {}\nTasks {}\nApproved plan {}",
                field("batch")?,
                count,
                field("plan")?
            );
            if let Some(reused) = body["reused_from"].as_object() {
                summary.push_str(&format!(
                    "\nReused from workflow version {}\nExecution {}\nNode {}\nPrior result SHA-256 {}",
                    reused["definition"]["version"],
                    reused["execution"].as_str().unwrap_or_default(),
                    reused["node"].as_str().unwrap_or_default(),
                    reused["artifact_sha256"].as_str().unwrap_or_default()
                ));
            }
            return Ok(summary);
        }
        return Ok(format!(
            "Workspace {}\nBranch {}\nStarting commit {}\nApproved plan {}",
            field("allocation")?,
            field("branch")?,
            field("source_sha")?,
            field("plan")?
        ));
    }
    anyhow::ensure!(events.iter().any(|e|matches!(&e.transition,Transition::ArtifactProduced{node:n,output,digest:hash} if n==node && output=="artifact_ref" && hash==digest)),"output is not recorded for this node");
    let bytes = read(store, &path(key, execution, node))?;
    anyhow::ensure!(
        format!("{:x}", Sha256::digest(&bytes)) == digest,
        "recorded output changed"
    );
    match producer.node_type {
        NodeType::Activity => inspection::summary(&bytes),
        NodeType::Agent => draft::markdown(&bytes),
        _ => anyhow::bail!("no view for this artifact type"),
    }
}
