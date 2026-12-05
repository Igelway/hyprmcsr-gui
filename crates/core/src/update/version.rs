use std::cmp::Ordering;
use std::fmt;

use crate::error::{Error, Result};

/// A small semver implementation. It intentionally accepts one- and two-part
/// versions and a leading `v` so it can compare release tags (`v0.3.0`) with
/// `git describe` output, while still applying semver prerelease ordering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Vec<Identifier>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Identifier {
    Numeric(u64),
    Text(String),
}

impl Version {
    pub fn parse(input: &str) -> Result<Self> {
        parse(input).ok_or_else(|| Error::Update(format!("invalid version {input:?}")))
    }

    /// Parses the value embedded by `crates/core/build.rs`. A dirty or
    /// `git describe` suffix is build metadata, not a prerelease, so it is
    /// removed before comparison.
    pub fn parse_current(input: &str) -> Result<Self> {
        Self::parse(&clean_current(input))
    }

    pub fn core(&self) -> String {
        format!("{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.core())?;
        if !self.prerelease.is_empty() {
            let text = self
                .prerelease
                .iter()
                .map(|identifier| match identifier {
                    Identifier::Numeric(value) => value.to_string(),
                    Identifier::Text(value) => value.clone(),
                })
                .collect::<Vec<_>>()
                .join(".");
            write!(f, "-{text}")?;
        }
        Ok(())
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| compare_prerelease(&self.prerelease, &other.prerelease))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(left: &[Identifier], right: &[Identifier]) -> Ordering {
    match (left.is_empty(), right.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        (false, false) => {}
    }
    for (left, right) in left.iter().zip(right.iter()) {
        let ordering = match (left, right) {
            (Identifier::Numeric(left), Identifier::Numeric(right)) => left.cmp(right),
            (Identifier::Numeric(_), Identifier::Text(_)) => Ordering::Less,
            (Identifier::Text(_), Identifier::Numeric(_)) => Ordering::Greater,
            (Identifier::Text(left), Identifier::Text(right)) => left.cmp(right),
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    left.len().cmp(&right.len())
}

fn parse(raw: &str) -> Option<Version> {
    let raw = raw.trim();
    let raw = raw.strip_prefix('v').unwrap_or(raw);
    let raw = raw.split('+').next().unwrap_or(raw);
    let (core, prerelease) = match raw.split_once('-') {
        Some((core, prerelease)) => (core, Some(prerelease)),
        None => (raw, None),
    };
    let mut numbers = core.split('.');
    let major = numbers.next()?.parse().ok()?;
    let minor = numbers.next().unwrap_or("0").parse().ok()?;
    let patch = numbers.next().unwrap_or("0").parse().ok()?;
    if numbers.next().is_some() {
        return None;
    }
    let prerelease = match prerelease {
        Some(value) => parse_prerelease(value)?,
        None => Vec::new(),
    };
    Some(Version {
        major,
        minor,
        patch,
        prerelease,
    })
}

fn parse_prerelease(raw: &str) -> Option<Vec<Identifier>> {
    if raw.is_empty() {
        return None;
    }
    raw.split('.')
        .map(|part| {
            if part.is_empty()
                || !part
                    .chars()
                    .all(|char| char.is_ascii_alphanumeric() || char == '-')
            {
                return None;
            }
            if part.chars().all(|char| char.is_ascii_digit()) {
                part.parse().ok().map(Identifier::Numeric)
            } else {
                Some(Identifier::Text(part.to_string()))
            }
        })
        .collect()
}

fn clean_current(input: &str) -> String {
    let raw = input.trim();
    let raw = raw.strip_prefix('v').unwrap_or(raw);
    let raw = raw.strip_suffix("-dirty").unwrap_or(raw);
    let parts: Vec<&str> = raw.split('-').collect();
    if parts.len() >= 3 {
        let count = parts[parts.len() - 2];
        let commit = parts[parts.len() - 1];
        let is_describe_suffix = !count.is_empty()
            && count.chars().all(|char| char.is_ascii_digit())
            && commit.strip_prefix('g').is_some_and(|hash| {
                !hash.is_empty() && hash.chars().all(|char| char.is_ascii_hexdigit())
            });
        if is_describe_suffix {
            return parts[..parts.len() - 2].join("-");
        }
    }
    raw.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(value: &str) -> Version {
        Version::parse(value).unwrap()
    }

    #[test]
    fn compares_numeric_components_not_lexicographically() {
        assert!(version("0.9.0") < version("0.10.0"));
        assert!(version("v1.2.3") > version("1.2.2"));
        assert_eq!(version("v1.2.3").to_string(), "1.2.3");
    }

    #[test]
    fn prereleases_are_lower_than_the_release() {
        assert!(version("1.0.0-rc.1") < version("1.0.0"));
        assert!(version("1.0.0-alpha") < version("1.0.0-beta"));
        assert!(version("1.0.0-2") < version("1.0.0-10"));
        assert!(version("1.0.0-alpha") < version("1.0.0-alpha.1"));
    }

    #[test]
    fn git_describe_suffix_is_not_a_prerelease() {
        assert_eq!(version(&clean_current("0.3.0")), version("0.3.0"));
        assert_eq!(
            version(&clean_current("0.3.0-4-gabc1234-dirty")),
            version("0.3.0")
        );
        assert_eq!(
            version(&clean_current("0.3.0-rc.1-4-gabc1234")),
            version("0.3.0-rc.1")
        );
    }

    #[test]
    fn rejects_malformed_versions() {
        assert!(Version::parse("").is_err());
        assert!(Version::parse("not-a-version").is_err());
        assert!(Version::parse("1.2.3.4").is_err());
        assert!(Version::parse("1.0.0-").is_err());
    }
}
