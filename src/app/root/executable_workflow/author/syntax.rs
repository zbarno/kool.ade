//! The compiler accepts a closed DSL. Supply its calling convention along with
//! the task-specific capability contract before an author starts an attempt.
use super::*;
use crate::artifacts::planning_store::StoreError;
use sha2::{Digest, Sha256};

const SYNTAX: &str = "WorkflowBuilder name, node ids and Python bindings match [a-z][a-z0-9_]{0,63}. Put human-readable text in display_name. The only node methods are w.activity, w.agent, w.approval, w.complete, w.review_loop, w.repair_loop and w.task_group. Each accepts id, display_name and depends_on. For a capability call use w.activity(capability=..., inputs={...}); for a provider step use w.agent(role=..., operation=..., inputs={...}). For example, repository.inspect is an activity capability and specification.generate is an agent operation. Output references use prior_node.output('field'); declare outputs only on w.complete. Use only nodes and arguments required by the assigned template.";

pub(super) fn render_attempt(
    store: &PlanningStore,
    path: &str,
    mut input: RoleInputV1,
) -> anyhow::Result<RenderedPrompt> {
    match store.read(format!("{path}/invocation.json")) {
        Ok(bytes) => {
            // Recovery verifies both prompt hashes before consuming the stored
            // response. Reconstruct the old prompt for an existing old claim.
            let claim: serde_json::Value = serde_json::from_slice(&bytes)?;
            let original = render(&input).map_err(anyhow::Error::msg)?;
            let digest = format!("{:x}", Sha256::digest(original.user.as_bytes()));
            if claim
                .pointer("/identity/user_sha256")
                .and_then(|v| v.as_str())
                == Some(&digest)
            {
                return Ok(original);
            }
        }
        Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let RolePayloadV1::WorkflowAuthor {
        capability_contract,
        ..
    } = &mut input.payload
    else {
        anyhow::bail!("workflow author syntax requires an author assignment");
    };
    capability_contract.push(SYNTAX.to_owned());
    render(&input).map_err(anyhow::Error::msg)
}
