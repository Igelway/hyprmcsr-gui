//! The built-in Markdown manual and its stable topic index.
//!
//! Topics are embedded with `include_str!` so the binary needs no runtime
//! asset files; packaging only ships the executable.
//!
//! Ids are lowercase and hyphenated and must not be renamed once published.
//! Later manual batches add new ids (`obs`, and so on) without changing these.

pub struct Topic {
    pub id: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub aliases: &'static [&'static str],
    content: &'static str,
}

impl Topic {
    pub fn content(&self) -> &'static str {
        self.content
    }
}

const TOPICS: &[Topic] = &[
    Topic {
        id: "overview",
        title: "Overview",
        summary: "what hyprmcsr is and how to read this manual",
        aliases: &["index", "contents"],
        content: include_str!("../manual/overview.md"),
    },
    Topic {
        id: "cli",
        title: "Command-line interface",
        summary: "commands, profiles and machine-readable output",
        aliases: &["commands"],
        content: include_str!("../manual/cli.md"),
    },
    Topic {
        id: "configuration",
        title: "Configuration",
        summary: "profile, repository and state files",
        aliases: &["config"],
        content: include_str!("../manual/configuration.md"),
    },
    Topic {
        id: "modes",
        title: "Window modes",
        summary: "mode sizes, hooks and switching",
        aliases: &["mode"],
        content: include_str!("../manual/modes.md"),
    },
    Topic {
        id: "boat-eye",
        title: "Boat-eye mode",
        summary: "the wide boat-eye window mode",
        aliases: &["boateye"],
        content: include_str!("../manual/boat-eye.md"),
    },
    Topic {
        id: "audio",
        title: "Audio splitting",
        summary: "PipeWire game and Discord outputs",
        aliases: &["splitter"],
        content: include_str!("../manual/audio.md"),
    },
    Topic {
        id: "troubleshooting",
        title: "Troubleshooting",
        summary: "common problems and checks",
        aliases: &["troubleshoot"],
        content: include_str!("../manual/troubleshooting.md"),
    },
];

pub fn topics() -> &'static [Topic] {
    TOPICS
}

pub fn find(query: &str) -> Option<&'static Topic> {
    let query = query.trim().to_ascii_lowercase();
    TOPICS
        .iter()
        .find(|topic| topic.id == query || topic.aliases.iter().any(|alias| *alias == query))
}

pub fn render_list() -> String {
    let mut out = String::new();
    for topic in TOPICS {
        out.push_str(topic.id);
        out.push_str(&" ".repeat(18usize.saturating_sub(topic.id.len())));
        out.push_str(topic.title);
        out.push('\n');
    }
    out
}

pub fn render_index() -> String {
    let mut out = String::from(
        "hyprmcsr manual\n\nUsage:\n  hyprmcsr man <topic>\n  hyprmcsr man --list\n\nTopics:\n",
    );
    for topic in TOPICS {
        out.push_str("  ");
        out.push_str(topic.id);
        out.push_str(&" ".repeat(18usize.saturating_sub(topic.id.len())));
        out.push_str(topic.summary);
        out.push('\n');
    }
    out.push_str(
        "\nRun `hyprmcsr man <topic>` for a topic. Unknown topics print this list and exit with status 2.\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_topic_resolves_to_non_empty_content() {
        for topic in topics() {
            assert!(
                !topic.content().trim().is_empty(),
                "topic {} has no embedded content",
                topic.id
            );
            assert!(
                find(topic.id).is_some_and(|found| found.id == topic.id),
                "topic {} does not resolve through the index",
                topic.id
            );
        }
    }

    #[test]
    fn aliases_resolve_to_their_canonical_topic() {
        assert_eq!(find("boateye").map(|topic| topic.id), Some("boat-eye"));
        assert_eq!(find(" BOAT-EYE ").map(|topic| topic.id), Some("boat-eye"));
        assert_eq!(find("config").map(|topic| topic.id), Some("configuration"));
    }

    #[test]
    fn unknown_topic_is_rejected() {
        assert!(find("does-not-exist").is_none());
    }

    #[test]
    fn topic_list_is_stable_and_matches_the_index() {
        let ids: Vec<_> = topics().iter().map(|topic| topic.id).collect();
        assert_eq!(
            ids,
            [
                "overview",
                "cli",
                "configuration",
                "modes",
                "boat-eye",
                "audio",
                "troubleshooting",
            ]
        );

        let list = render_list();
        assert_eq!(list.lines().count(), topics().len());
        for topic in topics() {
            assert!(list.contains(topic.id));
            assert!(render_index().contains(topic.id));
        }
    }
}
