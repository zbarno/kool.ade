use super::*;
pub(in crate::app::root::tick::activity::runtime_qa) fn scenario_synthesis_evidence(
    project: &Project,
    task: &TaskRecord,
    prepared: &PreparedRequest,
) -> Result<crate::runtime_qa::scenario_synthesis::QaScenarioSourceEvidenceV1, String> {
    let current = prepare(project, task)?;
    if current.request != prepared.request
        || current.build_receipt != prepared.build_receipt
        || current.target != prepared.target
        || current.artifact_paths != prepared.artifact_paths
    {
        return Err(
            "Runtime QA build, target, or artifact set changed during scenario synthesis.".into(),
        );
    }
    source_evidence(&current)?.with_feedback(
        task.qa_execution
            .as_ref()
            .and_then(|qa| qa.scenario_feedback.clone()),
    )
}

pub(in crate::app::root::tick::activity::runtime_qa) fn source_evidence(
    current: &PreparedRequest,
) -> Result<crate::runtime_qa::scenario_synthesis::QaScenarioSourceEvidenceV1, String> {
    use crate::runtime_qa::scenario_synthesis::QaScenarioSourceEvidenceV1;
    if let Some(path) = current.request.desktop_git_bundle_path()? {
        QaScenarioSourceEvidenceV1::from_git_fixture(
            &current.task_clone,
            &current.artifact_paths,
            &current.build_receipt.artifact_hashes,
            path,
        )
    } else {
        QaScenarioSourceEvidenceV1::from_prepared(
            &current.task_clone,
            &current.artifact_paths,
            &current.build_receipt.artifact_hashes,
        )
    }
}
