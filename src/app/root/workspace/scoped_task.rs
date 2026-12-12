use crate::core::planning_work::Work;

pub(in crate::app::root) fn scoped_task_key(work: Option<&Work>, key: &str) -> Option<String> {
    work.filter(|work| work.task_intent_root_uid().is_some())
        .map(|_| key.to_owned())
}
