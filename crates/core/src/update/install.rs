use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::http::{Http, ensure_success};
use super::release::Asset;
use super::sha256;
use crate::error::{Error, Result};

pub fn download_verified(
    http: &dyn Http,
    asset: &Asset,
    expected: &str,
    destination: &Path,
) -> Result<()> {
    let bytes = download(http, asset)?;
    sha256::verify_hex(&asset.name, &bytes, expected)?;
    write_bytes(destination, &bytes, 0o644)
}

pub fn download(http: &dyn Http, asset: &Asset) -> Result<Vec<u8>> {
    let response = http.get(&asset.browser_download_url)?;
    ensure_success(&asset.browser_download_url, response)
}

pub fn write_bytes(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let mut file = fs::File::create(path).map_err(|source| Error::Write {
        path: path.to_path_buf(),
        source,
    })?;
    file.write_all(bytes).map_err(|source| Error::Write {
        path: path.to_path_buf(),
        source,
    })?;
    file.sync_all().map_err(|source| Error::Write {
        path: path.to_path_buf(),
        source,
    })?;
    drop(file);
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(|source| Error::Write {
        path: path.to_path_buf(),
        source,
    })
}

pub fn download_path_for(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("hyprmcsr");
    target.with_file_name(format!(".{name}.download.{}", std::process::id()))
}

/// Replaces `target` with `temporary` using `rename(2)` on the same
/// filesystem. The previous file is kept as a hidden `.previous` sibling so a
/// failed or bad update can be rolled back manually.
pub fn replace_executable(temporary: &Path, target: &Path) -> Result<Option<PathBuf>> {
    if !temporary.is_file() {
        return Err(Error::Update(format!(
            "download {} is missing; refusing to replace {}",
            temporary.display(),
            target.display()
        )));
    }
    fs::set_permissions(temporary, fs::Permissions::from_mode(0o755)).map_err(|source| {
        Error::Write {
            path: temporary.to_path_buf(),
            source,
        }
    })?;

    let name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("hyprmcsr");
    let backup = target.with_file_name(format!(".{name}.previous"));
    if backup.exists() {
        fs::remove_file(&backup).map_err(|source| Error::Write {
            path: backup.clone(),
            source,
        })?;
    }

    let had_target = target.is_file();
    if had_target {
        fs::rename(target, &backup).map_err(|source| Error::Write {
            path: target.to_path_buf(),
            source,
        })?;
    }
    match fs::rename(temporary, target) {
        Ok(()) => Ok(had_target.then_some(backup)),
        Err(error) => {
            if had_target {
                let _ = fs::rename(&backup, target);
            }
            Err(Error::Update(format!(
                "cannot replace {}: {error}",
                target.display()
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::http::HttpResponse;

    struct OneHttp {
        url: String,
        body: Vec<u8>,
    }

    impl Http for OneHttp {
        fn get(&self, url: &str) -> Result<HttpResponse> {
            assert_eq!(url, self.url);
            Ok(HttpResponse {
                status: 200,
                body: self.body.clone(),
                rate_limit_remaining: Some(10),
            })
        }
    }

    fn asset(url: &str) -> Asset {
        Asset {
            name: "asset.bin".to_string(),
            browser_download_url: url.to_string(),
        }
    }

    #[test]
    fn verifies_a_download_before_writing_it() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("asset.bin");
        let http = OneHttp {
            url: "https://example.com/asset.bin".to_string(),
            body: b"abc".to_vec(),
        };
        let expected = sha256::hex(b"abc");

        download_verified(&http, &asset(&http.url), &expected, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"abc");

        let wrong = sha256::hex(b"other");
        assert!(download_verified(&http, &asset(&http.url), &wrong, &target).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"abc");
    }

    #[test]
    fn atomic_replace_keeps_a_backup() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("hyprmcsr");
        let download = temp.path().join(".hyprmcsr.download");
        fs::write(&target, b"old").unwrap();
        fs::write(&download, b"new").unwrap();

        let backup = replace_executable(&download, &target).unwrap().unwrap();

        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert_eq!(fs::read(&backup).unwrap(), b"old");
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert!(!download.exists());
    }

    #[test]
    fn a_missing_download_never_touches_the_target() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("hyprmcsr");
        fs::write(&target, b"old").unwrap();

        assert!(replace_executable(&temp.path().join("missing"), &target).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"old");
    }

    #[test]
    fn parse_checksums_can_be_used_for_downloads() {
        let sums = sha256::parse_checksums(&format!("{}  asset.bin\n", sha256::hex(b"abc")));
        let http = OneHttp {
            url: "https://example.com/asset.bin".to_string(),
            body: b"abc".to_vec(),
        };
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("asset.bin");
        let expected = sums.get("asset.bin").unwrap();
        download_verified(&http, &asset(&http.url), expected, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"abc");
    }
}
