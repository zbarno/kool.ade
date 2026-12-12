/// Treat the index strictly as navigation data: append one deterministic link
/// inside its Navigation section and never inspect or execute other text.
pub(in crate::app::root::feature_approval) fn add_navigation_link(
    index: &str,
    uid: &str,
) -> anyhow::Result<String> {
    crate::core::published_specs::add_sorted_feature_link(index, uid)
}

pub(in crate::app::root::feature_approval) fn add_navigation_entry(
    index: &str,
    label: &str,
    path: &str,
    description: &str,
) -> anyhow::Result<String> {
    let start = index
        .find("# Navigation")
        .ok_or_else(|| anyhow::anyhow!("navigation index has no Navigation section"))?;
    let after = start + "# Navigation".len();
    let end = index[after..]
        .find("\n# ")
        .map(|offset| after + offset)
        .unwrap_or(index.len());
    let section = &index[after..end];
    if section
        .lines()
        .any(|line| line.contains(&format!("]({path})")))
    {
        return Ok(index.to_owned());
    }
    let entry = NavigationEntry::new(label, path);
    let mut section_offset = 0;
    let mut last_entry_end = None;
    let insert_at = section
        .split_inclusive('\n')
        .find_map(|line| {
            let parsed = NavigationEntry::from_line(line.trim_end_matches(['\r', '\n']));
            if parsed.is_some() {
                last_entry_end = Some(after + section_offset + line.len());
            }
            let insert_before = parsed.is_some_and(|parsed| entry < parsed);
            let position = insert_before.then_some(after + section_offset);
            section_offset += line.len();
            position
        })
        .unwrap_or_else(|| last_entry_end.unwrap_or(end));
    let separator = if index[..insert_at].ends_with('\n') {
        ""
    } else {
        "\n"
    };
    let link = format!("{separator}- [{label}]({path}) - {description}\n");
    Ok(format!(
        "{}{}{}",
        &index[..insert_at],
        link,
        &index[insert_at..]
    ))
}

#[derive(Eq, PartialEq)]
struct NavigationEntry<'a> {
    directory: bool,
    name: &'a str,
}

impl<'a> NavigationEntry<'a> {
    fn new(label: &'a str, path: &'a str) -> Self {
        let directory = label.ends_with('/') || path.ends_with("/AGENTS.md");
        let name = if directory {
            label.trim_end_matches('/')
        } else {
            label
        };
        Self { directory, name }
    }

    fn from_line(line: &'a str) -> Option<Self> {
        let link = line.strip_prefix("- [")?;
        let (label, target) = link.split_once("](")?;
        let path = target.split_once(')')?.0;
        Some(Self::new(label, path))
    }
}

impl Ord for NavigationEntry<'_> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.directory
            .cmp(&other.directory)
            .then_with(|| self.name.cmp(other.name))
    }
}

impl PartialOrd for NavigationEntry<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use super::add_navigation_entry;

    const DIRECTORY: &str =
        "- [architecture/](./architecture/AGENTS.md) - Index for architecture documentation.";
    const FILE_ALPHA: &str = "- [alpha.md](./alpha.md) - Read for Alpha.";
    const FILE_BETA: &str = "- [beta.md](./beta.md) - Read for Beta.";
    const FILE_ZULU: &str = "- [zulu.md](./zulu.md) - Read for Zulu.";

    #[test]
    fn inserts_before_first_file_without_changing_other_bytes() {
        let index = format!("# Navigation\n\n{FILE_ZULU}\n\n# Other\nKeep exactly.\n");
        let updated =
            add_navigation_entry(&index, "alpha.md", "./alpha.md", "Read for Alpha.").unwrap();
        assert_eq!(
            updated,
            format!("# Navigation\n\n{FILE_ALPHA}\n{FILE_ZULU}\n\n# Other\nKeep exactly.\n")
        );
    }

    #[test]
    fn inserts_between_files_and_before_directories() {
        let index = format!("# Navigation\n\n{FILE_ALPHA}\n{FILE_ZULU}\n{DIRECTORY}\n");
        let updated =
            add_navigation_entry(&index, "middle.md", "./middle.md", "Read for Middle.").unwrap();
        assert_eq!(
            updated,
            format!(
                "# Navigation\n\n{FILE_ALPHA}\n- [middle.md](./middle.md) - Read for Middle.\n{FILE_ZULU}\n{DIRECTORY}\n"
            )
        );
    }

    #[test]
    fn inserts_after_files_in_sorted_directory_order() {
        let index = format!("# Navigation\n\n{FILE_ALPHA}\n{DIRECTORY}\n");
        let updated = add_navigation_entry(
            &index,
            "features/",
            "./features/AGENTS.md",
            "Published feature specifications.",
        )
        .unwrap();
        assert_eq!(
            updated,
            format!(
                "# Navigation\n\n{FILE_ALPHA}\n{DIRECTORY}\n- [features/](./features/AGENTS.md) - Published feature specifications.\n"
            )
        );
    }

    #[test]
    fn keeps_existing_entry_and_is_idempotent() {
        let index = format!("# Navigation\n\n{FILE_ALPHA}\n{FILE_ZULU}\n");
        let updated =
            add_navigation_entry(&index, "alpha.md", "./alpha.md", "Changed text.").unwrap();
        assert_eq!(updated, index);
    }

    #[test]
    fn does_not_insert_into_the_next_section() {
        let index = format!("# Navigation\n\n{FILE_ALPHA}\n{FILE_ZULU}\n\n# Notes\n{FILE_BETA}\n");
        let updated = add_navigation_entry(&index, "zzz.md", "./zzz.md", "Read for Zzz.").unwrap();
        assert_eq!(
            updated,
            format!(
                "# Navigation\n\n{FILE_ALPHA}\n{FILE_ZULU}\n- [zzz.md](./zzz.md) - Read for Zzz.\n\n# Notes\n{FILE_BETA}\n"
            )
        );
    }
}
