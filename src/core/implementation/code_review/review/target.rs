use super::*;

pub(super) struct ReviewTarget<'a> {
    pub(super) head: &'a str,
    pub(super) task_uid: &'a str,
    pub(super) feature_id: String,
    pub(super) specification: &'a str,
}

impl<'a> ReviewTarget<'a> {
    pub(super) fn from_state(state: &'a Implementation) -> anyhow::Result<Self> {
        let head = state.verified_head.as_deref().ok_or_else(|| {
            anyhow::anyhow!("Independent code review is blocked: verified task head is missing")
        })?;
        let task_uid = state.task_uid.as_deref().ok_or_else(|| {
            anyhow::anyhow!("Independent code review is blocked: stable task identity is missing")
        })?;
        let feature_id = state
            .ticket_text
            .lines()
            .find_map(|line| line.strip_prefix("Feature: "))
            .and_then(|value| {
                crate::core::workflow::feature_ids_in(value)
                    .into_iter()
                    .next()
            })
            .ok_or_else(|| {
                anyhow::anyhow!("Independent code review is blocked: feature identity is missing")
            })?;
        let specification = state
            .approved_specification
            .as_deref()
            .filter(|text| !text.trim().is_empty())
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "Independent code review is blocked: approved task specification is missing"
                )
            })?;
        Ok(Self {
            head,
            task_uid,
            feature_id,
            specification,
        })
    }
}
