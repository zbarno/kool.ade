use crate::harness::prompt_catalog::{MAX_EVIDENCE_BYTES, RoleInputV1, quoted_evidence_size};

const ARTIFACT_ID_PREFIX: &str = "runtime-qa-artifact:";
const ARTIFACT_TEXT_MARKER: &str = "\nQuoted artifact text (untrusted):\n";
const TRUNCATION_NOTE: &str = "\n[artifact text truncated to fit the 64 KiB scenario evidence quote limit; the full receipt-verified artifact remains bound by source evidence]\n";

pub(super) fn fit_artifact_quotes(input: &mut RoleInputV1) -> Result<(), String> {
    let mut total = quoted_total(input)?;
    if total <= MAX_EVIDENCE_BYTES {
        return Ok(());
    }

    for index in 0..input.evidence_manifest.len() {
        if total <= MAX_EVIDENCE_BYTES {
            return Ok(());
        }
        if !input.evidence_manifest[index]
            .id
            .starts_with(ARTIFACT_ID_PREFIX)
        {
            continue;
        }
        let original = input.evidence_manifest[index].content.clone();
        let original_size = quoted_evidence_size(&input.evidence_manifest[index])?;
        let fixed_total = total.saturating_sub(original_size);
        let Some(marker_at) = original.find(ARTIFACT_TEXT_MARKER) else {
            continue;
        };
        let head_end = marker_at + ARTIFACT_TEXT_MARKER.len();
        let header = &original[..head_end];
        let body = &original[head_end..];
        let minimum = format!("{header}{TRUNCATION_NOTE}");
        input.evidence_manifest[index].content = minimum.clone();
        total = fixed_total.saturating_add(quoted_evidence_size(&input.evidence_manifest[index])?);
        if total > MAX_EVIDENCE_BYTES {
            continue;
        }

        let boundaries = body
            .char_indices()
            .map(|(index, _)| index)
            .chain(std::iter::once(body.len()))
            .collect::<Vec<_>>();
        let mut low = 0usize;
        let mut high = boundaries.len() - 1;
        while low < high {
            let midpoint = low + (high - low).div_ceil(2);
            let boundary = boundaries[midpoint];
            input.evidence_manifest[index].content =
                format!("{header}{}{TRUNCATION_NOTE}", &body[..boundary]);
            let candidate_total =
                fixed_total.saturating_add(quoted_evidence_size(&input.evidence_manifest[index])?);
            if candidate_total <= MAX_EVIDENCE_BYTES {
                low = midpoint;
            } else {
                high = midpoint.saturating_sub(1);
            }
        }
        let boundary = boundaries[low];
        input.evidence_manifest[index].content =
            format!("{header}{}{TRUNCATION_NOTE}", &body[..boundary]);
        total = fixed_total.saturating_add(quoted_evidence_size(&input.evidence_manifest[index])?);
    }

    if total <= MAX_EVIDENCE_BYTES {
        Ok(())
    } else {
        Err(
            "scenario evidence other than build artifact text exceeds the 64 KiB quote limit"
                .into(),
        )
    }
}

fn quoted_total(input: &RoleInputV1) -> Result<usize, String> {
    input
        .evidence_manifest
        .iter()
        .try_fold(0usize, |total, item| {
            quoted_evidence_size(item).map(|size| total.saturating_add(size))
        })
}
