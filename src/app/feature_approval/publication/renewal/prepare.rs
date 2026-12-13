use super::*;

/// Build the exact public document set shown to the operator and later saved
/// as renewed consent. Only index navigation is derived from the new baseline.
pub(super) fn changes(
    reader: &PublishedSpecReader,
    pin: &crate::core::published_specs::PublishedSpecPin,
    feature_uid: &str,
    markdown: &str,
) -> anyhow::Result<Vec<crate::core::spec_publication::DocumentationChange>> {
    let feature_index = "docs/koolade/features/AGENTS.md";
    let root_index = "docs/koolade/AGENTS.md";
    let baseline_feature = reader
        .read_optional(pin, feature_index)?
        .map_or_else(|| "# Navigation\n".to_owned(), |doc| doc.content);
    let baseline_root = reader
        .read_optional(pin, root_index)?
        .map_or_else(|| "# Navigation\n".to_owned(), |doc| doc.content);
    Ok(vec![
        crate::core::spec_publication::DocumentationChange {
            path: document_path(feature_uid),
            content: markdown.to_owned(),
        },
        crate::core::spec_publication::DocumentationChange {
            path: feature_index.into(),
            content: add_navigation_link(&baseline_feature, feature_uid)?,
        },
        crate::core::spec_publication::DocumentationChange {
            path: root_index.into(),
            content: add_navigation_entry(
                &baseline_root,
                "features/AGENTS.md",
                "./features/AGENTS.md",
                "Published feature specifications.",
            )?,
        },
    ])
}
