//! The compiler accepts a closed DSL. Supply its calling convention along with
//! the task-specific capability contract before an author starts an attempt.
use super::*;
use crate::artifacts::planning_store::StoreError;
use sha2::{Digest, Sha256};

const SYNTAX: &str = "WorkflowBuilder name, node ids and Python bindings match [a-z][a-z0-9_]{0,63}. Put human-readable text in display_name. The only node methods are w.activity, w.agent, w.approval, w.complete, w.review_loop, w.repair_loop and w.task_group. Each accepts id, display_name and depends_on. For a capability call use w.activity(capability=..., inputs={...}); for a provider step use w.agent(role=..., operation=..., inputs={...}). For example, repository.inspect is an activity capability and specification.generate is an agent operation. Output references use prior_node.output('field'); declare outputs only on w.complete. Use only nodes and arguments required by the assigned template.";

const LOOP_ARGUMENTS: &str = "Use the exact keyword subject for the reviewed or validated output reference: w.review_loop(subject=..., reviewer_role=..., remediation_role=..., max_attempts=...) and w.repair_loop(subject=..., validation_recipe=..., repair_role=..., max_attempts=...). Pass the assigned roles, recipe and bounded attempt count from the template.";

const COMPLETION: &str = "Use a distinct Python name for each bound node. For an approval, pass kind and subject to w.approval; subject is the preceding node's output reference. Finish the graph in two statements: first call w.complete(id=..., depends_on=[...], outputs={...}) as an unassigned statement, with the final dependencies and outputs required by the template. Then write workflow = w.build() with no arguments. Reserve the name workflow for that last assignment.";

pub(super) fn render_attempt(
    store: &PlanningStore,
    path: &str,
    mut input: RoleInputV1,
) -> anyhow::Result<RenderedPrompt> {
    let claim = match store.read(format!("{path}/invocation.json")) {
        Ok(bytes) => Some(serde_json::from_slice::<serde_json::Value>(&bytes)?),
        Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    // Existing attempts must reproduce the exact user prompt captured at dispatch.
    // Try each historical form before adding the next calling convention.
    let implementation = matches!(
        &input.payload,
        RolePayloadV1::WorkflowAuthor {
            phase: SourceFile::Implementation,
            ..
        }
    );
    let activities = "Use w.activity for both workspace.prepare and implementation.decompose. Set capability='implementation.decompose', inputs={'plan': w.input('approved_plan')} and depends_on=[workspace], where workspace is the workspace.prepare activity.";
    for guidance in [SYNTAX, LOOP_ARGUMENTS]
        .into_iter()
        .chain(implementation.then_some(activities))
        .chain([COMPLETION])
    {
        if let Some(claim) = &claim {
            let historical = render(&input).map_err(anyhow::Error::msg)?;
            let digest = format!("{:x}", Sha256::digest(historical.user.as_bytes()));
            if claim
                .pointer("/identity/user_sha256")
                .and_then(|v| v.as_str())
                == Some(&digest)
            {
                return Ok(historical);
            }
        }
        let RolePayloadV1::WorkflowAuthor {
            capability_contract,
            ..
        } = &mut input.payload
        else {
            anyhow::bail!("workflow author syntax requires an author assignment");
        };
        capability_contract.push(guidance.to_owned());
    }
    render(&input).map_err(anyhow::Error::msg)
}
