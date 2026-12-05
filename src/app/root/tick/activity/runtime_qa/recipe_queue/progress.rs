use crate::{app::session::Project, harness::LiveProgress};

pub(crate) fn record(project: &mut Project, ticket: &str, update: LiveProgress) {
    let requests = update.dependency_requests.clone();
    let new_requests = {
        let activity = project.activity.tasks.entry(ticket.to_owned()).or_default();
        let new_requests = requests
            .into_iter()
            .filter(|request| {
                !activity
                    .dependency_requests
                    .iter()
                    .any(|known| known.id == request.id)
            })
            .collect::<Vec<_>>();
        activity.update(update);
        new_requests
    };
    for request in new_requests {
        if request.status != crate::harness::DependencyRequestStatus::Failed {
            project
                .activity
                .pending_dependency_reviews
                .push((ticket.to_owned(), request));
        }
    }
    project.save_task_activity(ticket);
    project.activity.mark_ticket_dirty(ticket);
}
