mod input;
mod scope;

pub(super) use input::build_request;
pub(super) use scope::{collect_scope, validate_included_tasks};

#[cfg(target_os = "linux")]
pub(super) use input::{RequestSubject, render_request};
#[cfg(target_os = "linux")]
pub(super) use scope::{ScopeInputs, bind_scope};

const CHUNK_BYTES: usize = 8 * 1024;

/// Use identical UTF-8 boundaries when freezing evidence identifiers and rendering the request.
fn chunks(content: &str) -> impl Iterator<Item = &str> {
    let mut remaining = Some(content);
    std::iter::from_fn(move || {
        let text = remaining.take()?;
        let end = text.floor_char_boundary(CHUNK_BYTES.min(text.len()));
        let (chunk, rest) = text.split_at(end);
        remaining = (!rest.is_empty()).then_some(rest);
        Some(chunk)
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn chunk_ids_follow_utf8_boundaries_at_the_evidence_limit() {
        let text = format!(
            "{}é{}",
            "a".repeat(super::CHUNK_BYTES - 1),
            "b".repeat(super::CHUNK_BYTES - 1)
        );
        let chunks: Vec<_> = super::chunks(&text).collect();
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks.concat(), text);
        assert_eq!(super::chunks("").collect::<Vec<_>>(), [""]);
    }
}
