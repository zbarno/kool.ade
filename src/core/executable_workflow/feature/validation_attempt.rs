//! Validation receipts are terminal observations. A dispatch without a receipt
//! still owns its current slot, including after a controller restart.
use super::{ObservedEvent, Transition};

pub(super) fn number(
    events: &[ObservedEvent],
    node: &str,
    recorded: Option<&str>,
) -> anyhow::Result<usize> {
    let mut count = 0;
    let mut found = None;
    for event in events {
        match &event.transition {
            Transition::ValidationChecked {
                node: id, digest, ..
            }
            | Transition::ValidationOutcomeUnknown {
                node: id, digest, ..
            } if id == node => {
                count += 1;
                if recorded == Some(digest) {
                    anyhow::ensure!(found.is_none(), "ambiguous validation receipt");
                    found = Some(count);
                }
            }
            _ => {}
        }
    }
    if recorded.is_some() {
        found.ok_or_else(|| anyhow::anyhow!("validation receipt is missing"))
    } else {
        Ok(count + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipts_select_the_matching_attempt_for_each_node() {
        let event = |node: &str, digest: &str, passed| ObservedEvent {
            schema_version: 1,
            execution: uuid::Uuid::nil(),
            graph_digest: String::new(),
            sequence: 1,
            observed_at: chrono::Utc::now(),
            transition: Transition::ValidationChecked {
                node: node.into(),
                digest: digest.into(),
                subject: "source".into(),
                passed,
            },
        };
        let mut events = vec![
            event("check", "first", false),
            event("other", "second", true),
        ];
        assert_eq!(number(&events, "check", None).unwrap(), 2);
        assert!(number(&events, "check", Some("second")).is_err());
        events.push(event("check", "second", true));
        assert_eq!(number(&events, "check", Some("second")).unwrap(), 2);
        assert_eq!(number(&events, "check", Some("first")).unwrap(), 1);
        let mut unknown = events[2].clone();
        unknown.transition = Transition::ValidationOutcomeUnknown {
            node: "check".into(),
            subject: "source".into(),
            digest: "interrupted".into(),
        };
        events.push(unknown);
        assert_eq!(number(&events, "check", Some("interrupted")).unwrap(), 3);
        events.push(events[0].clone());
        assert!(number(&events, "check", Some("first")).is_err());
    }
}
