use serde::Deserialize;

use crate::error::{Error, Result};

use super::version::Version;

#[derive(Debug, Clone, Deserialize)]
pub struct Release {
    #[serde(default)]
    pub tag_name: String,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub browser_download_url: String,
}

impl Release {
    pub fn version(&self) -> Option<Version> {
        Version::parse(&self.tag_name).ok()
    }

    pub fn checksum_asset(&self) -> Option<&Asset> {
        self.assets.iter().find(|asset| {
            let name = asset.name.to_ascii_lowercase();
            name == "sha256sums" || name == "sha256sums.txt" || name.starts_with("sha256sums.")
        })
    }

    pub fn asset_for(&self, kind: AssetKind, arch: &str) -> Result<&Asset> {
        let suffix = kind.suffix();
        let candidates: Vec<&Asset> = self
            .assets
            .iter()
            .filter(|asset| asset.name.to_ascii_lowercase().ends_with(suffix))
            .collect();
        match candidates.len() {
            0 => Err(Error::Update(format!(
                "release {} has no {} asset",
                self.tag_name,
                kind.label()
            ))),
            1 => Ok(candidates[0]),
            _ => {
                let tokens = arch_tokens(arch);
                let matching: Vec<&Asset> = candidates
                    .iter()
                    .copied()
                    .filter(|asset| {
                        tokens
                            .iter()
                            .any(|token| asset.name.to_ascii_lowercase().contains(token))
                    })
                    .collect();
                match matching.len() {
                    1 => Ok(matching[0]),
                    0 => Err(Error::Update(format!(
                        "release {} has several {} assets and none matches architecture {arch}",
                        self.tag_name,
                        kind.label()
                    ))),
                    _ => Err(Error::Update(format!(
                        "release {} has several {} assets for architecture {arch}",
                        self.tag_name,
                        kind.label()
                    ))),
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetKind {
    AppImage,
    Deb,
    Tarball,
}

impl AssetKind {
    fn suffix(self) -> &'static str {
        match self {
            AssetKind::AppImage => ".appimage",
            AssetKind::Deb => ".deb",
            AssetKind::Tarball => ".tar.gz",
        }
    }

    fn label(self) -> &'static str {
        match self {
            AssetKind::AppImage => "AppImage",
            AssetKind::Deb => ".deb",
            AssetKind::Tarball => "tarball",
        }
    }
}

pub fn select_release<'a>(
    releases: &'a [Release],
    include_prerelease: bool,
    pin: Option<&Version>,
    skip: Option<&Version>,
) -> Option<&'a Release> {
    releases
        .iter()
        .filter(|release| !release.draft)
        .filter(|release| include_prerelease || !release.prerelease)
        .filter_map(|release| Some((release.version()?, release)))
        .filter(|(version, _)| skip != Some(version))
        .filter(|(version, _)| pin.is_none_or(|pin| version <= pin))
        .max_by(|(left, _), (right, _)| left.cmp(right))
        .map(|(_, release)| release)
}

fn arch_tokens(arch: &str) -> Vec<&'static str> {
    match arch {
        "x86_64" => vec!["x86_64", "amd64"],
        "aarch64" => vec!["aarch64", "arm64"],
        "arm" => vec!["arm"],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELEASES: &str = r#"[
      {
        "tag_name": "v0.2.0",
        "draft": false,
        "prerelease": false,
        "html_url": "https://github.com/Igelway/hyprmcsr-gui/releases/tag/v0.2.0",
        "assets": [
          {"name": "hyprmcsr_0.2.0_amd64.deb", "browser_download_url": "https://example.com/a.deb"},
          {"name": "hyprmcsr-0.2.0-x86_64.AppImage", "browser_download_url": "https://example.com/a.AppImage"},
          {"name": "SHA256SUMS", "browser_download_url": "https://example.com/SHA256SUMS"}
        ]
      },
      {
        "tag_name": "v0.3.0-rc.1",
        "draft": false,
        "prerelease": true,
        "assets": [
          {"name": "hyprmcsr_0.3.0.rc.1_amd64.deb", "browser_download_url": "https://example.com/rc.deb"}
        ]
      },
      {
        "tag_name": "v0.3.0",
        "draft": false,
        "prerelease": false,
        "html_url": "https://github.com/Igelway/hyprmcsr-gui/releases/tag/v0.3.0",
        "assets": [
          {"name": "hyprmcsr_0.3.0_amd64.deb", "browser_download_url": "https://example.com/b.deb"},
          {"name": "hyprmcsr_0.3.0_arm64.deb", "browser_download_url": "https://example.com/b-arm.deb"},
          {"name": "hyprmcsr-0.3.0-x86_64.AppImage", "browser_download_url": "https://example.com/b.AppImage"},
          {"name": "hyprmcsr-0.3.0-x86_64.tar.gz", "browser_download_url": "https://example.com/b.tar.gz"},
          {"name": "SHA256SUMS", "browser_download_url": "https://example.com/SHA256SUMS"}
        ]
      },
      {
        "tag_name": "v0.4.0",
        "draft": true,
        "prerelease": false,
        "assets": []
      }
    ]"#;

    fn releases() -> Vec<Release> {
        serde_json::from_str(RELEASES).unwrap()
    }

    #[test]
    fn selects_the_highest_stable_release_by_semver() {
        let releases = releases();
        let release = select_release(&releases, false, None, None).unwrap();
        assert_eq!(release.tag_name, "v0.3.0");
        assert_eq!(release.version().unwrap().to_string(), "0.3.0");
    }

    #[test]
    fn prereleases_require_opt_in() {
        let releases = releases();
        let release = select_release(&releases, true, None, None).unwrap();
        assert_eq!(release.tag_name, "v0.3.0");
        let pinned = Version::parse("0.3.0-rc.1").unwrap();
        let release = select_release(&releases, true, Some(&pinned), None).unwrap();
        assert_eq!(release.tag_name, "v0.3.0-rc.1");
    }

    #[test]
    fn pin_and_skip_filter_releases() {
        let releases = releases();
        let pin = Version::parse("0.2.0").unwrap();
        assert_eq!(
            select_release(&releases, false, Some(&pin), None)
                .unwrap()
                .tag_name,
            "v0.2.0"
        );
        let skip = Version::parse("0.3.0").unwrap();
        assert_eq!(
            select_release(&releases, false, None, Some(&skip))
                .unwrap()
                .tag_name,
            "v0.2.0"
        );
    }

    #[test]
    fn selects_assets_for_the_current_architecture() {
        let releases = releases();
        let release = select_release(&releases, false, None, None).unwrap();
        assert_eq!(
            release.asset_for(AssetKind::Deb, "x86_64").unwrap().name,
            "hyprmcsr_0.3.0_amd64.deb"
        );
        assert_eq!(
            release.asset_for(AssetKind::Deb, "aarch64").unwrap().name,
            "hyprmcsr_0.3.0_arm64.deb"
        );
        assert_eq!(
            release
                .asset_for(AssetKind::AppImage, "x86_64")
                .unwrap()
                .name,
            "hyprmcsr-0.3.0-x86_64.AppImage"
        );
        assert_eq!(
            release
                .asset_for(AssetKind::Tarball, "x86_64")
                .unwrap()
                .name,
            "hyprmcsr-0.3.0-x86_64.tar.gz"
        );
        assert_eq!(release.checksum_asset().unwrap().name, "SHA256SUMS");
    }

    #[test]
    fn a_release_without_the_requested_asset_is_an_error() {
        let releases = releases();
        let release = &releases[1];
        assert!(release.asset_for(AssetKind::AppImage, "x86_64").is_err());
    }
}
