use super::SettingsTab;

/// One manual page reachable from a settings tab. Keeping the mapping in one
/// enum means a new tab must name its destination here instead of growing an
/// ad-hoc URL inside the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DocTopic {
    Profile,
    Modes,
    Projector,
    Input,
    Programs,
    Monitors,
    Tools,
    Advanced,
    System,
}

impl DocTopic {
    #[cfg(test)]
    pub const ALL: [DocTopic; 9] = [
        DocTopic::Profile,
        DocTopic::Modes,
        DocTopic::Projector,
        DocTopic::Input,
        DocTopic::Programs,
        DocTopic::Monitors,
        DocTopic::Tools,
        DocTopic::Advanced,
        DocTopic::System,
    ];

    /// Repository-relative path, optionally with the heading anchor the page
    /// actually carries.
    pub fn path(self) -> &'static str {
        match self {
            DocTopic::Profile => {
                "docs/manual/001-install-and-setup.md#create-the-configuration-files"
            }
            DocTopic::Modes => "docs/manual/012-keybinds-and-modes.md#modes",
            DocTopic::Projector => "docs/CONFIG.md#projector-projector",
            DocTopic::Input => "docs/manual/014-kanata.md#gui-input-tab-recommended",
            DocTopic::Programs => "docs/manual/003-usage.md#run-jar-files",
            DocTopic::Monitors => {
                "docs/manual/000-hyprland-setup.md#what-hyprmcsr-needs-from-hyprland"
            }
            DocTopic::Tools => "docs/manual/015-jar-download.md#configuration-format",
            DocTopic::Advanced => "docs/CONFIG.md#profile-json",
            DocTopic::System => "docs/manual/020-troubleshooting.md",
        }
    }

    pub fn url(self) -> String {
        format!(
            "https://github.com/Igelway/hyprmcsr-gui/blob/main/{}",
            self.path()
        )
    }

    /// Short destination name used by the tooltip so the link states where it
    /// leads without opening the page.
    pub fn hint(self) -> &'static str {
        match self {
            DocTopic::Profile => "Open “Installation and setup” in the manual.",
            DocTopic::Modes => "Open “Keybinds and modes” in the manual.",
            DocTopic::Projector => "Open the projector section of the configuration contract.",
            DocTopic::Input => "Open the Kanata input manual.",
            DocTopic::Programs => "Open “Run JAR files” in the usage manual.",
            DocTopic::Monitors => "Open the Hyprland setup manual.",
            DocTopic::Tools => "Open the JAR download manual.",
            DocTopic::Advanced => "Open the profile JSON contract.",
            DocTopic::System => "Open the troubleshooting manual.",
        }
    }
}

impl SettingsTab {
    pub fn doc_topic(self) -> DocTopic {
        match self {
            SettingsTab::Profile => DocTopic::Profile,
            SettingsTab::Modes => DocTopic::Modes,
            SettingsTab::Projector => DocTopic::Projector,
            SettingsTab::Input => DocTopic::Input,
            SettingsTab::Programs => DocTopic::Programs,
            SettingsTab::Monitors => DocTopic::Monitors,
            SettingsTab::Tools => DocTopic::Tools,
            SettingsTab::Advanced => DocTopic::Advanced,
            SettingsTab::System => DocTopic::System,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DocTopic, SettingsTab};
    use std::collections::BTreeSet;
    use std::path::Path;

    fn repo_root() -> &'static Path {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("crates/gui sits two levels below the repository root")
    }

    #[test]
    fn every_topic_points_at_an_existing_page() {
        let root = repo_root();
        for topic in DocTopic::ALL {
            let file = topic.path().split('#').next().expect("path before anchor");
            let full = root.join(file);
            assert!(
                full.is_file(),
                "{topic:?} points at a missing file: {}",
                full.display()
            );
        }
    }

    #[test]
    fn every_url_uses_the_blob_main_shape() {
        for topic in DocTopic::ALL {
            assert_eq!(
                topic.url(),
                format!(
                    "https://github.com/Igelway/hyprmcsr-gui/blob/main/{}",
                    topic.path()
                ),
                "unexpected URL for {topic:?}"
            );
        }
    }

    #[test]
    fn every_tab_maps_to_exactly_one_topic() {
        let mut covered = BTreeSet::new();
        for tab in SettingsTab::ALL {
            covered.insert(tab.doc_topic());
        }
        let expected: BTreeSet<_> = DocTopic::ALL.into_iter().collect();
        assert_eq!(covered, expected);
    }
}
