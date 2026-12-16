use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

/// How much of the quick-launch bar is shown. Persisted in `gui.json` so the
/// chosen state survives a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuickLaunchBar {
    #[default]
    Expanded,
    Collapsed,
    Hidden,
}

impl QuickLaunchBar {
    pub const ALL: [QuickLaunchBar; 3] = [
        QuickLaunchBar::Expanded,
        QuickLaunchBar::Collapsed,
        QuickLaunchBar::Hidden,
    ];

    pub fn label(self) -> &'static str {
        match self {
            QuickLaunchBar::Expanded => "Expanded",
            QuickLaunchBar::Collapsed => "Collapsed",
            QuickLaunchBar::Hidden => "Hidden",
        }
    }
}

/// One run-jar entry in the quick-launch bar. Minecraft is rendered separately
/// as the fixed first entry with its own icon; tools carry a deterministic
/// two-letter code derived from the repository name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickTool {
    pub name: String,
    pub slug: Option<String>,
    pub code: String,
}

/// Builds the quick-launch tool list from the repositories map. The map is a
/// `BTreeMap`, so the order is deterministic and independent of file order.
pub fn tools(repositories: &BTreeMap<String, String>) -> Vec<QuickTool> {
    let names: Vec<String> = repositories.keys().cloned().collect();
    let codes = unique_codes(&names);
    repositories
        .iter()
        .zip(codes)
        .map(|((name, slug), code)| QuickTool {
            name: name.clone(),
            slug: (!slug.trim().is_empty()).then(|| slug.clone()),
            code,
        })
        .collect()
}

/// Derives unique two-letter codes for the given tool names.
///
/// Names are assigned in sorted order so the result is deterministic even if
/// the caller passes a different input order. On a code collision the next
/// letter of the name is used, and a final exhaustive A-Z fallback guarantees
/// uniqueness for pathological inputs.
pub fn unique_codes(names: &[String]) -> Vec<String> {
    let mut order: Vec<usize> = (0..names.len()).collect();
    order.sort_by(|&a, &b| names[a].cmp(&names[b]).then(a.cmp(&b)));

    let mut used = HashSet::new();
    let mut codes = vec![String::new(); names.len()];
    for index in order {
        let letters = code_letters(&names[index]);
        let code = next_code(&letters, &used);
        used.insert(code.clone());
        codes[index] = code;
    }
    codes
}

/// Letters of a tool name in code priority order:
/// - names with separators use the first letter of every part, then the rest;
///   `Ninjabrain-Bot` -> `NB`, `PaceMan-Tracker` -> `PT`, `Map-Check` -> `MC`
/// - a single token with at least two capitals uses those capitals first;
///   `NinjaLink` -> `NL`
/// - otherwise the name's letters in order; `modcheck` -> `MO`
fn code_letters(name: &str) -> Vec<char> {
    let parts: Vec<Vec<char>> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(|part| {
            part.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<Vec<char>>()
        })
        .filter(|part| !part.is_empty())
        .collect();

    if parts.len() >= 2 {
        let mut letters = Vec::new();
        for part in &parts {
            let initial = part
                .iter()
                .copied()
                .find(|c| c.is_alphabetic())
                .or_else(|| part.first().copied())
                .unwrap_or('X');
            letters.push(upper(initial));
        }
        for part in &parts {
            letters.extend(part.iter().skip(1).copied().map(upper));
        }
        return letters.into_iter().filter(|c| c.is_alphabetic()).collect();
    }

    let token = parts.into_iter().next().unwrap_or_default();
    let capitals: Vec<char> = token.iter().copied().filter(|c| c.is_uppercase()).collect();
    let mut ordered = Vec::new();
    if capitals.len() >= 2 {
        ordered.extend(capitals);
        ordered.extend(token.iter().copied().filter(|c| !c.is_uppercase()));
    } else {
        ordered.extend(token);
    }
    ordered
        .into_iter()
        .filter(|c| c.is_alphabetic())
        .map(upper)
        .collect()
}

fn upper(c: char) -> char {
    c.to_uppercase().next().unwrap_or(c)
}

fn next_code(letters: &[char], used: &HashSet<String>) -> String {
    let fallback = ['X', 'X'];
    let first = letters.first().copied().unwrap_or(fallback[0]);
    let second = letters.get(1).copied().unwrap_or(fallback[1]);

    let mut candidates = Vec::new();
    candidates.push([first, second]);
    for &letter in letters.iter().skip(2) {
        candidates.push([first, letter]);
    }
    for pair in letters.windows(2).skip(1) {
        candidates.push([pair[0], pair[1]]);
    }
    for &letter in letters {
        for other in letters {
            candidates.push([letter, *other]);
        }
    }

    for candidate in candidates {
        let code: String = candidate.into_iter().collect();
        if code.len() == 2 && code.chars().all(|c| c.is_ascii_uppercase()) && !used.contains(&code)
        {
            return code;
        }
    }
    for a in 'A'..='Z' {
        for b in 'A'..='Z' {
            let code = format!("{a}{b}");
            if !used.contains(&code) {
                return code;
            }
        }
    }
    "ZZ".to_string()
}

/// Short label under a tile. The full name stays available in the hover
/// tooltip, so long names are ellipsized here to keep tiles compact.
pub fn short_label(name: &str, max_chars: usize) -> String {
    if name.chars().count() <= max_chars {
        return name.to_string();
    }
    let mut out: String = name.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(names: &[&str]) -> Vec<String> {
        unique_codes(
            &names
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn codes_match_the_documented_examples() {
        assert_eq!(
            codes(&[
                "Map-Check",
                "NinjaLink",
                "Ninjabrain-Bot",
                "PaceMan-Tracker",
                "modcheck"
            ]),
            vec!["MC", "NL", "NB", "PT", "MO"]
        );
    }

    #[test]
    fn collisions_take_the_next_letter_of_the_name() {
        let result = codes(&["Ninja-Link", "Ninja-Laser"]);
        assert_eq!(result, vec!["NI", "NL"]);
        assert_ne!(result[0], result[1]);
    }

    #[test]
    fn derivation_is_deterministic_and_order_independent() {
        let names = ["NinjaLink", "Ninja-Laser", "modcheck"];
        let forward = codes(&names);
        let reversed = codes(&["modcheck", "Ninja-Laser", "NinjaLink"]);
        let by_name = |list: &[String]| {
            list.iter()
                .zip(unique_codes(list))
                .map(|(name, code)| (name.clone(), code))
                .collect::<BTreeMap<_, _>>()
        };
        assert_eq!(
            names
                .iter()
                .zip(forward)
                .map(|(name, code)| (name.to_string(), code))
                .collect::<BTreeMap<_, _>>(),
            ["modcheck", "Ninja-Laser", "NinjaLink"]
                .iter()
                .zip(reversed)
                .map(|(name, code)| (name.to_string(), code))
                .collect::<BTreeMap<_, _>>()
        );
        assert_eq!(
            by_name(&names.iter().map(|s| s.to_string()).collect::<Vec<_>>()).len(),
            3
        );
        assert_eq!(codes(&names), codes(&names));
    }

    #[test]
    fn every_code_is_two_ascii_letters_and_unique() {
        let names = [
            "Ninja-Link",
            "Ninja-Laser",
            "Ninja-Log",
            "Map-Check",
            "modcheck",
            "A-B",
            "-",
            "1",
            "PaceMan-Tracker",
        ];
        let result = codes(&names);
        let unique: HashSet<&String> = result.iter().collect();
        assert_eq!(unique.len(), names.len());
        for code in &result {
            assert_eq!(code.len(), 2, "{code}");
            assert!(code.chars().all(|c| c.is_ascii_uppercase()), "{code}");
        }
    }

    #[test]
    fn tools_keep_repository_order_and_slug() {
        let mut repositories = BTreeMap::new();
        repositories.insert(
            "Ninjabrain-Bot".to_string(),
            "Ninjabrain1/Ninjabrain-Bot".to_string(),
        );
        repositories.insert("modcheck".to_string(), "owner/modcheck".to_string());
        let list = tools(&repositories);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "Ninjabrain-Bot");
        assert_eq!(list[0].code, "NB");
        assert_eq!(list[0].slug.as_deref(), Some("Ninjabrain1/Ninjabrain-Bot"));
        assert_eq!(list[1].name, "modcheck");
        assert_eq!(list[1].code, "MO");
    }

    #[test]
    fn short_labels_keep_short_names_and_ellipsize_long_ones() {
        assert_eq!(short_label("NinjaLink", 10), "NinjaLink");
        assert_eq!(short_label("Ninjabrain-Bot", 10), "Ninjabrai…");
    }

    #[test]
    fn quick_launch_bar_round_trips_and_defaults_to_expanded() {
        assert_eq!(QuickLaunchBar::default(), QuickLaunchBar::Expanded);
        for state in QuickLaunchBar::ALL {
            let text = serde_json::to_string(&state).unwrap();
            let back: QuickLaunchBar = serde_json::from_str(&text).unwrap();
            assert_eq!(back, state);
        }
    }
}
