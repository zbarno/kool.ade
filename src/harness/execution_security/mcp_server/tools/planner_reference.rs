use serde_json::{Value, json};

use super::{CallResponse, ServerConfig};

pub(super) fn call(
    config_path: &std::path::Path,
    config: &ServerConfig,
    arguments: &Value,
) -> CallResponse {
    let response = (|| -> Result<String, String> {
        let request: crate::artifacts::reference_selection::PlannerReferenceChunkRequest =
            serde_json::from_value(arguments.clone()).map_err(|_| {
                "A byte offset is required; paths and extra fields are not accepted".to_owned()
            })?;
        let binding = super::super::super::session_bridge::SessionBinding {
            session_id: config.session_id.clone(),
            capability_id: config.capability_id.clone(),
            target_id: config.target_id.clone().unwrap_or_else(|| "local".into()),
            target_arch: config.target_arch.clone(),
            task_id: config.task_id.clone(),
            workspace_id: config.workspace_id.clone(),
            access: match config.access {
                super::super::BoundaryAccess::ReadOnly => "read_only",
                super::super::BoundaryAccess::Implementation => "implementation",
                _ => return Err("Planner reference is unavailable in this session".into()),
            }
            .into(),
        };
        let chunk = super::super::super::session_bridge::request_planner_reference(
            config_path,
            &binding,
            &config
                .planner_reference
                .as_ref()
                .ok_or_else(|| "Planner reference capability is unavailable".to_owned())?
                .binding,
            request.offset,
        )
        .map_err(|error| format!("Selected Planner reference is unavailable: {error:#}"))?;
        if let Some(access) = &config.planner_reference
            && (chunk.sha256 != access.sha256 || chunk.total_bytes != access.total_bytes)
        {
            return Err("Selected Planner reference lease changed".into());
        }
        serde_json::to_string(&chunk)
            .map_err(|_| "Planner reference chunk could not be encoded".into())
    })();
    let (text, is_error) = match response {
        Ok(text) => (text, false),
        Err(error) => (error, true),
    };
    CallResponse {
        response: json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }),
        after_delivery: None,
    }
}
