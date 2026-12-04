//! Stable links to the user documentation on GitHub. The GUI opens these in the
//! user's browser through `client::open_url`; there is no embedded manual.
//!
//! Prefer whole topic pages over deep anchors so the links stay valid when the
//! guides are reorganised.

pub const USAGE: &str =
    "https://github.com/Igelway/hyprmcsr-gui/blob/main/docs/manual/003-usage.md";
pub const CONFIGURATION: &str =
    "https://github.com/Igelway/hyprmcsr-gui/blob/main/docs/manual/004-configuration.md";
pub const CONFIG_REFERENCE: &str =
    "https://github.com/Igelway/hyprmcsr-gui/blob/main/docs/CONFIG.md";
pub const PRISMLAUNCHER: &str =
    "https://github.com/Igelway/hyprmcsr-gui/blob/main/docs/manual/010-prismlauncher.md";
pub const AUDIO_SPLITTING: &str =
    "https://github.com/Igelway/hyprmcsr-gui/blob/main/docs/manual/011-audio-splitting.md";
pub const KEYBINDS: &str =
    "https://github.com/Igelway/hyprmcsr-gui/blob/main/docs/manual/012-keybinds-and-modes.md";
pub const KANATA: &str =
    "https://github.com/Igelway/hyprmcsr-gui/blob/main/docs/manual/014-kanata.md";
pub const JAR_DOWNLOAD: &str =
    "https://github.com/Igelway/hyprmcsr-gui/blob/main/docs/manual/015-jar-download.md";
pub const BOAT_EYE: &str =
    "https://github.com/Igelway/hyprmcsr-gui/blob/main/docs/manual/016-boateye.md";
pub const TROUBLESHOOTING: &str =
    "https://github.com/Igelway/hyprmcsr-gui/blob/main/docs/manual/020-troubleshooting.md";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_stay_on_the_github_docs_tree() {
        for url in [
            USAGE,
            CONFIGURATION,
            CONFIG_REFERENCE,
            PRISMLAUNCHER,
            AUDIO_SPLITTING,
            KEYBINDS,
            KANATA,
            JAR_DOWNLOAD,
            BOAT_EYE,
            TROUBLESHOOTING,
        ] {
            assert!(
                url.starts_with("https://github.com/Igelway/hyprmcsr-gui/blob/main/docs/"),
                "{url}"
            );
        }
    }
}
