use crate::error::AppError;
use crate::harness::{DependencyRequestStatus, LiveProgress};

/// Report broker decisions before accepting a provider's final response.
pub(crate) fn resource_attention(
    bridge: Option<&super::ResourceBridge>,
    progress: &std::sync::mpsc::Sender<LiveProgress>,
) -> Option<AppError> {
    let bridge = bridge?;
    if let Err(detail) = bridge.close_admission() {
        return Some(AppError::Other(format!("Needs Attention: {detail}.")));
    }
    if let Some(request) = bridge.dependency_request() {
        let detail = request.summary();
        let retry_failed = request.preparation.as_ref().is_some_and(|preparation| {
            preparation.retry_result == Some(crate::harness::DependencyRetryResult::Failed)
        });
        let _ = progress.send(LiveProgress {
            activity: Some(if retry_failed {
                "Offline command failed after dependency preparation".into()
            } else if request.status == DependencyRequestStatus::Prepared {
                "Dependency prepared".into()
            } else {
                "Dependency request needs authorization".into()
            }),
            dependency_requests: vec![request.clone()],
            ..Default::default()
        });
        if retry_failed {
            return Some(AppError::Other(format!(
                "Needs Attention: offline command failed after preparation. {detail}"
            )));
        }
        if request.status != DependencyRequestStatus::Prepared {
            return Some(AppError::Other(format!(
                "Needs Attention: a specific dependency request needs review. {detail}"
            )));
        }
    }
    bridge.attention_detail().map(|detail| AppError::Other(format!(
        "Needs Attention: the worker requested a resource that requires operator review. {detail}"
    )))
}
