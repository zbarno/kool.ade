use super::BrokerContext;
use crate::harness::DependencyRequest;

pub(super) fn set_dependency_request(
    context: &BrokerContext<'_>,
    request: &mut DependencyRequest,
) -> anyhow::Result<()> {
    if let Some(session) = context.execution_session.as_deref()
        && let Some(waiting) = dependency_execution_waiting(request.status)
    {
        session
            .set_dependency_approval_waiting(waiting)
            .map_err(|error| anyhow::anyhow!("could not persist dependency wait state: {error}"))?;
    }
    if matches!(
        request.status,
        crate::harness::DependencyRequestStatus::AwaitingUser
            | crate::harness::DependencyRequestStatus::Authorized
            | crate::harness::DependencyRequestStatus::Denied
            | crate::harness::DependencyRequestStatus::Prepared
            | crate::harness::DependencyRequestStatus::Failed
    ) {
        let preparation = request
            .preparation
            .get_or_insert_with(crate::harness::DependencyPreparationTelemetry::default);
        if request.status == crate::harness::DependencyRequestStatus::AwaitingUser {
            preparation.status =
                Some(crate::harness::DependencyPreparationStatus::AuthorizationRequired);
        } else if request.status == crate::harness::DependencyRequestStatus::Denied {
            preparation.status = Some(crate::harness::DependencyPreparationStatus::Denied);
        } else if request.status == crate::harness::DependencyRequestStatus::Authorized {
            preparation.authorization_source = authorization_source(request.decision);
            preparation.status = None;
        } else if request.status == crate::harness::DependencyRequestStatus::Prepared
            && preparation.status.is_none()
        {
            preparation.status = Some(crate::harness::DependencyPreparationStatus::Prepared);
        } else if request.status == crate::harness::DependencyRequestStatus::Failed
            && preparation.status.is_none()
        {
            preparation.status = Some(match request.category {
                crate::harness::DependencyFailureCategory::DependencyPrivateRegistry => {
                    crate::harness::DependencyPreparationStatus::CredentialsRequired
                }
                crate::harness::DependencyFailureCategory::DependencyIntegrityFailure => {
                    crate::harness::DependencyPreparationStatus::IntegrityFailure
                }
                crate::harness::DependencyFailureCategory::DependencySourceNotAuthorized => {
                    crate::harness::DependencyPreparationStatus::SourceRejected
                }
                crate::harness::DependencyFailureCategory::DependencyManagerUnsupported => {
                    crate::harness::DependencyPreparationStatus::Unsupported
                }
                crate::harness::DependencyFailureCategory::DependencyPolicyDenied => {
                    crate::harness::DependencyPreparationStatus::Denied
                }
                _ => crate::harness::DependencyPreparationStatus::Error,
            });
        }
    }
    record_latest_restore_outcome(context, request)?;
    store_dependency_request(context, request);
    let activity = dependency_activity(request);
    let _ = context.progress.send(crate::harness::LiveProgress {
        activity: Some(activity.into()),
        dependency_requests: vec![request.clone()],
        ..Default::default()
    });
    Ok(())
}

fn record_latest_restore_outcome(
    context: &BrokerContext<'_>,
    request: &DependencyRequest,
) -> anyhow::Result<()> {
    if request.status != crate::harness::DependencyRequestStatus::Denied {
        return Ok(());
    }
    let Some(session) = context.execution_session.as_ref() else {
        return Ok(());
    };
    let store = crate::execution::DependencyCacheSnapshotStore::new(
        crate::persistence::state_root().join("runtime-qa-dependency-caches"),
    );
    store.invalidate_cargo_restore(
        request.task_id.as_str(),
        &session.workspace().project_id,
        &request.need,
        true,
    )
}

fn dependency_activity(request: &DependencyRequest) -> &'static str {
    let retry_failed = request.preparation.as_ref().is_some_and(|preparation| {
        preparation.retry_result == Some(crate::harness::DependencyRetryResult::Failed)
    });
    if retry_failed {
        "Offline command failed after dependency preparation"
    } else {
        match request.status {
            crate::harness::DependencyRequestStatus::ManagerReviewing => {
                "Man.ager is reviewing a dependency request"
            }
            crate::harness::DependencyRequestStatus::AwaitingUser => {
                "Dependency authorization needs your decision"
            }
            crate::harness::DependencyRequestStatus::Authorized => {
                "Dependency authorization was granted"
            }
            crate::harness::DependencyRequestStatus::Prepared => {
                "Authorized dependency preparation completed"
            }
            crate::harness::DependencyRequestStatus::Denied => {
                "Dependency authorization was denied"
            }
            crate::harness::DependencyRequestStatus::Pending => "Dependency request received",
            crate::harness::DependencyRequestStatus::Failed => {
                "Dependency preparation needs attention"
            }
        }
    }
}

fn dependency_execution_waiting(status: crate::harness::DependencyRequestStatus) -> Option<bool> {
    use crate::harness::DependencyRequestStatus as Status;
    match status {
        Status::ManagerReviewing | Status::AwaitingUser => Some(true),
        Status::Authorized | Status::Denied | Status::Prepared | Status::Failed => Some(false),
        Status::Pending => None,
    }
}

pub(in crate::harness::resource_bridge::broker) fn store_dependency_request(
    context: &BrokerContext<'_>,
    request: &DependencyRequest,
) {
    if let Ok(mut requests) = context.dependency.lock() {
        if let Some(existing) = requests
            .iter_mut()
            .find(|existing| existing.id == request.id)
        {
            *existing = request.clone();
        } else {
            requests.push(request.clone());
        }
    }
}

pub(super) fn authorization_source(
    decision: crate::harness::DependencyDecision,
) -> Option<crate::harness::DependencyAuthorizationSource> {
    match decision {
        crate::harness::DependencyDecision::AutoAuthorize => {
            Some(crate::harness::DependencyAuthorizationSource::Automatic)
        }
        crate::harness::DependencyDecision::AuthorizeForTask
        | crate::harness::DependencyDecision::AuthorizeForProject => {
            Some(crate::harness::DependencyAuthorizationSource::Manager)
        }
        crate::harness::DependencyDecision::UserAuthorizeForTask
        | crate::harness::DependencyDecision::UserAuthorizeForProject => {
            Some(crate::harness::DependencyAuthorizationSource::User)
        }
        crate::harness::DependencyDecision::RequiresUserAuthorization
        | crate::harness::DependencyDecision::Reject => None,
    }
}

#[cfg(test)]
mod tests {
    use super::dependency_execution_waiting;
    use crate::harness::DependencyRequestStatus as Status;

    #[test]
    fn failed_retry_progress_describes_the_offline_command() {
        let request = crate::harness::DependencyRequest {
            id: "dependency-test".into(),
            task_id: "task-test".into(),
            need: crate::harness::DependencyNeed {
                ecosystem: crate::harness::PackageEcosystem::Npm,
                package: Some("sample".into()),
                version: None,
                source: Some("https://registry.npmjs.org".into()),
                command: "npm install".into(),
                reason: "Add a package".into(),
                kind: crate::harness::DependencyKind::NewProjectDependency,
                lockfile_identity: None,
                introduced_packages: Vec::new(),
            },
            category: crate::harness::DependencyFailureCategory::Unknown,
            decision: crate::harness::DependencyDecision::AuthorizeForTask,
            rationale: "Approved package".into(),
            risk: "Low".into(),
            status: Status::Failed,
            preparation: Some(crate::harness::DependencyPreparationTelemetry {
                retry_result: Some(crate::harness::DependencyRetryResult::Failed),
                ..Default::default()
            }),
        };
        let activity = super::dependency_activity(&request);
        assert_eq!(
            activity,
            "Offline command failed after dependency preparation"
        );
    }

    #[test]
    fn dependency_broker_blocking_statuses_map_to_durable_execution_waits() {
        assert_eq!(
            dependency_execution_waiting(Status::ManagerReviewing),
            Some(true)
        );
        assert_eq!(
            dependency_execution_waiting(Status::AwaitingUser),
            Some(true)
        );
        for status in [
            Status::Authorized,
            Status::Denied,
            Status::Prepared,
            Status::Failed,
        ] {
            assert_eq!(dependency_execution_waiting(status), Some(false));
        }
        assert_eq!(dependency_execution_waiting(Status::Pending), None);
    }
}
