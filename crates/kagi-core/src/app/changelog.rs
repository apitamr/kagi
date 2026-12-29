//! Reading the release notes out of Kagi's changelog.

use crate::Version;

/**
 * The notes `changelog` has for the versions `wanted`, as Markdown, each under its number when
 * there is more than one; empty without any. What isn't released yet is never among them.
 */
#[must_use]
pub fn release_notes(changelog: &str, wanted: impl Fn(Version) -> bool) -> String {
    let sections: Vec<(Version, &str)> = changelog
        .split("\n## ")
        .filter_map(|section| {
            let (heading, notes) = section.split_once('\n')?;
            let version = heading.trim().parse().ok()?;
            wanted(version).then_some((version, notes.trim()))
        })
        .collect();
    if let [(_, notes)] = sections[..] {
        return notes.to_owned();
    }
    sections
        .iter()
        .map(|(version, notes)| format!("## {version}\n\n{notes}"))
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHANGELOG: &str = "# Changelog\n\nIntro.\n\n## Unreleased\n\n- Later.\n\n\
        ## 0.3.0\n\n### Added\n- **Ünï** 🐕.\n\n## 0.2.0\r\n\r\n- Two.\r\n\n## 0.1.0\n\n- One.\n";

    fn version(text: &str) -> Version {
        text.parse().unwrap()
    }

    #[test]
    fn one_version_has_its_notes_alone() {
        let notes = release_notes(CHANGELOG, |v| v == version("0.3.0"));
        assert_eq!(notes, "### Added\n- **Ünï** 🐕.");
        let notes = release_notes(CHANGELOG, |v| v == version("0.1.0"));
        assert_eq!(notes, "- One.", "the last one ends with the file");
    }

    #[test]
    fn several_versions_are_named_newest_first() {
        let notes = release_notes(CHANGELOG, |v| v > version("0.1.0"));
        assert_eq!(
            notes,
            "## 0.3.0\n\n### Added\n- **Ünï** 🐕.\n\n## 0.2.0\n\n- Two."
        );
    }

    #[test]
    fn nothing_wanted_or_written_is_empty() {
        assert_eq!(release_notes(CHANGELOG, |_| false), "");
        assert_eq!(release_notes("", |_| true), "");
        assert!(!release_notes(CHANGELOG, |_| true).contains("Later"));
    }
}
