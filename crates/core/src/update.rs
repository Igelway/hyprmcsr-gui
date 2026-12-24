use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::deps::find_command;
use crate::error::{Error, Result};
use crate::protocol::{DaemonStatus, Request, SessionStatus};

mod http;
mod install;
mod kind;
mod release;
pub(crate) mod sha256;
mod version;

pub use self::kind::InstallKindReport;
pub use self::version::Version;

use self::http::ReqwestHttp;
use self::http::{Http, ensure_success};
use self::kind::{CommandRunner, InstallKind, detect_with};
use self::release::{Asset, AssetKind, Release, select_release};

pub const DEFAULT_UPDATE_REPO: &str = "Igelway/hyprmcsr-gui";
const CHECK_CACHE_TTL_SECS: u64 = 600;

#[derive(Debug, Clone, Serialize)]
pub struct UpdateResult {
    pub method: String,
    pub version: String,
}

#[derive(Debug, Clone, Default)]
pub struct CheckOptions {
    pub include_prerelease: bool,
    pub pin: Option<String>,
    pub skip: Option<String>,
    /// Release repository slug (`owner/repo`). Defaults to the upstream repo.
    pub repo: Option<String>,
    /// Treat this directory as a git checkout instead of detecting the install.
    pub repo_dir: Option<PathBuf>,
    /// Override the executable used for install-kind detection (tests).
    pub executable: Option<PathBuf>,
    /// Ignore the short-lived check cache.
    pub refresh: bool,
}

impl CheckOptions {
    pub fn from_env() -> Self {
        Self {
            include_prerelease: env_flag("HYPRMCSR_UPDATE_PRERELEASE"),
            pin: env_value("HYPRMCSR_UPDATE_PIN"),
            skip: env_value("HYPRMCSR_UPDATE_SKIP"),
            repo: env_value("HYPRMCSR_UPDATE_REPO"),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckReport {
    pub current: String,
    pub latest: String,
    pub available: bool,
    pub prerelease: bool,
    pub install_kind: InstallKindReport,
    pub asset: Option<String>,
    pub checksum_asset: bool,
    pub release_url: Option<String>,
    pub note: Option<String>,
    pub recommendation: String,
}

#[derive(Debug, Clone, Default)]
pub struct ApplyOptions {
    pub check: CheckOptions,
    /// Run the explicit `pkexec` install for a `.deb` download.
    pub install_deb: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApplyReport {
    pub method: String,
    pub version: String,
    pub changed: bool,
    pub message: String,
    pub backup: Option<String>,
    pub command: Option<String>,
}

struct Resolved {
    kind: InstallKind,
    current: Version,
    target: Release,
    note: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct CachedCheck {
    checked_at: u64,
    signature: String,
    report: CheckReport,
}

pub fn check(options: &CheckOptions) -> Result<CheckReport> {
    if !options.refresh {
        if let Some(report) = load_cached_check(options) {
            return Ok(report);
        }
    }
    let http = ReqwestHttp::new()?;
    let report = check_with(&http, options)?;
    store_cached_check(options, &report);
    Ok(report)
}

pub fn check_with(http: &dyn Http, options: &CheckOptions) -> Result<CheckReport> {
    check_with_runner(http, &kind::SystemRunner, options)
}

fn check_with_runner(
    http: &dyn Http,
    runner: &dyn CommandRunner,
    options: &CheckOptions,
) -> Result<CheckReport> {
    let resolved = resolve_with(http, runner, options)?;
    Ok(report_for(&resolved))
}

pub fn apply(options: &ApplyOptions) -> Result<ApplyReport> {
    ensure_no_running_sessions()?;
    let http = ReqwestHttp::new()?;
    apply_with(&http, &kind::SystemRunner, options)
}

pub fn apply_with(
    http: &dyn Http,
    runner: &dyn CommandRunner,
    options: &ApplyOptions,
) -> Result<ApplyReport> {
    let resolved = resolve_with(http, runner, &options.check)?;
    let target_version = release_version(&resolved.target);
    if resolved
        .target
        .version()
        .is_some_and(|target| target <= resolved.current)
    {
        return Ok(ApplyReport {
            method: kind_label(&resolved.kind).to_string(),
            version: target_version,
            changed: false,
            message: format!("hyprmcsr is up to date ({}).", resolved.current),
            backup: None,
            command: None,
        });
    }
    match &resolved.kind {
        InstallKind::GitCheckout { repo } => {
            apply_git(repo, &resolved.target, &target_version, runner)
        }
        InstallKind::AppImage { path } => {
            apply_appimage(http, path, &resolved.target, &target_version)
        }
        InstallKind::Deb { .. } => {
            apply_deb(http, &resolved.target, &target_version, options.install_deb)
        }
        InstallKind::PackageManager { manager, .. } => Ok(ApplyReport {
            method: "package-manager".to_string(),
            version: target_version.clone(),
            changed: false,
            message: format!(
                "This hyprmcsr installation is managed by {}. Update it with `{}`.",
                manager.label(),
                manager.update_command()
            ),
            backup: None,
            command: Some(manager.update_command()),
        }),
        InstallKind::Unknown { path } => Ok(ApplyReport {
            method: "unknown".to_string(),
            version: target_version.clone(),
            changed: false,
            message: format!(
                "Unknown hyprmcsr installation at {}. Download {} from the releases page and install it manually.",
                path.display(),
                resolved.target.tag_name
            ),
            backup: None,
            command: None,
        }),
    }
}

fn resolve_with(
    http: &dyn Http,
    runner: &dyn CommandRunner,
    options: &CheckOptions,
) -> Result<Resolved> {
    let kind = if let Some(repo) = &options.repo_dir {
        InstallKind::GitCheckout { repo: repo.clone() }
    } else if options.executable.is_none() {
        kind::detect()?
    } else {
        let executable = options.executable.clone().unwrap_or_default();
        let appimage = std::env::var_os("APPIMAGE").map(PathBuf::from);
        detect_with(&executable, appimage.as_deref(), runner)
    };
    let current = Version::parse_current(&crate::version::information().version)?;
    let repository = repo_slug(options);
    let releases = fetch_releases(http, &repository)?;
    let pin = parse_optional_version(options.pin.as_deref())?;
    let skip = parse_optional_version(options.skip.as_deref())?;
    let target = select_release(
        &releases,
        options.include_prerelease,
        pin.as_ref(),
        skip.as_ref(),
    )
    .ok_or_else(|| {
        Error::Update(format!(
            "no release in {repository} matches the requested channel, pin or skip setting"
        ))
    })?;
    let note = release_note(
        &releases,
        options.include_prerelease,
        pin.as_ref(),
        skip.as_ref(),
    );
    Ok(Resolved {
        kind,
        current,
        target: target.clone(),
        note,
    })
}

fn report_for(resolved: &Resolved) -> CheckReport {
    let latest = release_version(&resolved.target);
    let available = resolved
        .target
        .version()
        .is_some_and(|target| target > resolved.current);
    let asset = asset_kind(&resolved.kind)
        .and_then(|kind| resolved.target.asset_for(kind, std::env::consts::ARCH).ok())
        .map(|asset| asset.name.clone());
    let checksum_asset = resolved.target.checksum_asset().is_some();
    CheckReport {
        current: resolved.current.to_string(),
        latest,
        available,
        prerelease: resolved.target.prerelease,
        install_kind: resolved.kind.report(),
        asset,
        checksum_asset,
        release_url: resolved.target.html_url.clone(),
        note: resolved.note.clone(),
        recommendation: recommendation(&resolved.kind, &resolved.target, available, checksum_asset),
    }
}

fn fetch_releases(http: &dyn Http, repository: &str) -> Result<Vec<Release>> {
    let url = format!("https://api.github.com/repos/{repository}/releases?per_page=30");
    let response = http.get(&url)?;
    let body = ensure_success(&url, response)?;
    serde_json::from_slice(&body)
        .map_err(|err| Error::Update(format!("cannot parse release JSON: {err}")))
}

fn apply_git(
    repo: &Path,
    target: &Release,
    target_version: &str,
    runner: &dyn CommandRunner,
) -> Result<ApplyReport> {
    let repo_text = repo.display().to_string();
    let dirty = runner
        .run("git", &["-C", &repo_text, "status", "--porcelain"])
        .ok_or_else(|| Error::Update("git is required to update a source checkout".to_string()))?;
    if !dirty.is_empty() {
        return Err(Error::Update(format!(
            "cannot update {}: the worktree has local changes; commit or stash them first",
            repo.display()
        )));
    }
    runner
        .run("git", &["-C", &repo_text, "fetch", "--tags", "origin"])
        .ok_or_else(|| Error::Update(format!("git fetch failed in {}", repo.display())))?;
    runner
        .run("git", &["-C", &repo_text, "checkout", &target.tag_name])
        .ok_or_else(|| {
            Error::Update(format!(
                "cannot check out {} in {}",
                target.tag_name,
                repo.display()
            ))
        })?;
    Ok(ApplyReport {
        method: "git".to_string(),
        version: target_version.to_string(),
        changed: true,
        message: format!(
            "Checked out {} in {}. Rebuild with `cargo build --release`; idle daemons restart themselves.",
            target.tag_name,
            repo.display()
        ),
        backup: None,
        command: None,
    })
}

fn apply_appimage(
    http: &dyn Http,
    path: &Path,
    target: &Release,
    target_version: &str,
) -> Result<ApplyReport> {
    let asset = target.asset_for(AssetKind::AppImage, std::env::consts::ARCH)?;
    let checksums = fetch_checksums(http, target)?;
    let expected = expected_checksum(&checksums, asset)?;
    let temporary = install::download_path_for(path);
    if let Err(error) = install::download_verified(http, asset, expected, &temporary) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    let backup = match install::replace_executable(&temporary, path) {
        Ok(backup) => backup,
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
    };
    Ok(ApplyReport {
        method: "appimage".to_string(),
        version: target_version.to_string(),
        changed: true,
        message: format!(
            "Replaced {} with the verified {} AppImage.",
            path.display(),
            target.tag_name
        ),
        backup: backup.map(|path| path.display().to_string()),
        command: None,
    })
}

fn apply_deb(
    http: &dyn Http,
    target: &Release,
    target_version: &str,
    install_deb: bool,
) -> Result<ApplyReport> {
    let asset = target.asset_for(AssetKind::Deb, std::env::consts::ARCH)?;
    let checksums = fetch_checksums(http, target)?;
    let expected = expected_checksum(&checksums, asset)?;
    let directory = update_download_dir()?;
    fs::create_dir_all(&directory).map_err(|source| Error::Write {
        path: directory.clone(),
        source,
    })?;
    let destination = directory.join(&asset.name);
    install::download_verified(http, asset, expected, &destination)?;

    let apt = find_command("apt-get");
    let dpkg = find_command("dpkg");
    let instruction = if apt.is_some() {
        format!("pkexec apt-get install -y {}", shell_quote(&destination))
    } else if dpkg.is_some() {
        format!("pkexec dpkg -i {}", shell_quote(&destination))
    } else {
        format!(
            "install {} with your package manager",
            shell_quote(&destination)
        )
    };

    if !install_deb {
        return Ok(ApplyReport {
            method: "deb".to_string(),
            version: target_version.to_string(),
            changed: false,
            message: format!(
                "Downloaded and verified {} ({}). Install it with:",
                destination.display(),
                target.tag_name
            ),
            backup: None,
            command: Some(instruction),
        });
    }

    let Some(pkexec) = find_command("pkexec") else {
        return Err(Error::Update(format!(
            "pkexec is not available; install the verified .deb manually with `{instruction}`"
        )));
    };
    let (program, args) = if let Some(apt) = apt {
        (
            apt,
            vec![
                "install".to_string(),
                "-y".to_string(),
                destination.display().to_string(),
            ],
        )
    } else if let Some(dpkg) = dpkg {
        (
            dpkg,
            vec!["-i".to_string(), destination.display().to_string()],
        )
    } else {
        return Err(Error::Update(
            "neither apt-get nor dpkg is available; install the .deb manually".to_string(),
        ));
    };
    let status = Command::new(pkexec)
        .arg(program)
        .args(args)
        .status()
        .map_err(|err| Error::Update(format!("cannot run pkexec: {err}")))?;
    if !status.success() {
        return Err(Error::Update(
            "the package manager did not install the .deb".to_string(),
        ));
    }
    Ok(ApplyReport {
        method: "deb".to_string(),
        version: target_version.to_string(),
        changed: true,
        message: format!("Installed the verified {} via pkexec.", target.tag_name),
        backup: None,
        command: Some(instruction),
    })
}

fn fetch_checksums(http: &dyn Http, target: &Release) -> Result<BTreeMap<String, String>> {
    let asset = target.checksum_asset().ok_or_else(|| {
        Error::Update(format!(
            "release {} has no SHA256SUMS asset; refusing unverified bytes",
            target.tag_name
        ))
    })?;
    let bytes = install::download(http, asset)?;
    Ok(sha256::parse_checksums(&String::from_utf8_lossy(&bytes)))
}

fn expected_checksum<'a>(
    checksums: &'a BTreeMap<String, String>,
    asset: &Asset,
) -> Result<&'a str> {
    sha256::lookup(checksums, &asset.name).ok_or_else(|| {
        Error::Update(format!(
            "no SHA-256 checksum for {} in SHA256SUMS",
            asset.name
        ))
    })
}

fn asset_kind(kind: &InstallKind) -> Option<AssetKind> {
    match kind {
        InstallKind::AppImage { .. } => Some(AssetKind::AppImage),
        InstallKind::Deb { .. } => Some(AssetKind::Deb),
        InstallKind::GitCheckout { .. }
        | InstallKind::PackageManager { .. }
        | InstallKind::Unknown { .. } => None,
    }
}

fn recommendation(
    kind: &InstallKind,
    target: &Release,
    available: bool,
    checksum_asset: bool,
) -> String {
    if !available {
        return "hyprmcsr is up to date.".to_string();
    }
    if !checksum_asset && matches!(kind, InstallKind::AppImage { .. } | InstallKind::Deb { .. }) {
        let release = target
            .html_url
            .as_deref()
            .unwrap_or("the GitHub releases page");
        return format!(
            "Release {} has no SHA256SUMS asset, so hyprmcsr refuses to download it. Download and install it manually from {release}.",
            target.tag_name
        );
    }
    match kind {
        InstallKind::GitCheckout { repo } => format!(
            "Run `hyprmcsr update` to fetch and check out {} in {}, then rebuild with `cargo build --release`; idle daemons restart themselves.",
            target.tag_name,
            repo.display()
        ),
        InstallKind::AppImage { path } => format!(
            "Run `hyprmcsr update` to download, verify and atomically replace {}.",
            path.display()
        ),
        InstallKind::Deb { .. } => {
            "Run `hyprmcsr update --install` to install the verified .deb via pkexec, or download it from the release page."
                .to_string()
        }
        InstallKind::PackageManager { manager, .. } => format!(
            "This installation is managed by {}; update it with `{}`.",
            manager.label(),
            manager.update_command()
        ),
        InstallKind::Unknown { path } => format!(
            "Unknown installation layout at {}; download {} from the release page and install it manually.",
            path.display(),
            target.tag_name
        ),
    }
}

fn kind_label(kind: &InstallKind) -> &'static str {
    match kind {
        InstallKind::GitCheckout { .. } => "git",
        InstallKind::AppImage { .. } => "appimage",
        InstallKind::Deb { .. } => "deb",
        InstallKind::PackageManager { .. } => "package-manager",
        InstallKind::Unknown { .. } => "unknown",
    }
}

fn release_version(target: &Release) -> String {
    target
        .version()
        .map(|version| version.to_string())
        .unwrap_or_else(|| target.tag_name.clone())
}

fn release_note(
    releases: &[Release],
    include_prerelease: bool,
    pin: Option<&Version>,
    skip: Option<&Version>,
) -> Option<String> {
    if let Some(pin) = pin {
        return Some(format!("Updates are pinned to {pin}."));
    }
    if let Some(skip) = skip {
        let highest =
            select_release(releases, include_prerelease, None, None).and_then(Release::version);
        if highest.as_ref() == Some(skip) {
            return Some(format!("Version {skip} is skipped."));
        }
    }
    None
}

fn parse_optional_version(value: Option<&str>) -> Result<Option<Version>> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(Version::parse)
        .transpose()
}

fn repo_slug(options: &CheckOptions) -> String {
    options
        .repo
        .clone()
        .or_else(|| env_value("HYPRMCSR_UPDATE_REPO"))
        .unwrap_or_else(|| DEFAULT_UPDATE_REPO.to_string())
}

fn env_value(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn env_flag(name: &str) -> bool {
    env_value(name).is_some_and(|value| {
        matches!(
            value.to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

fn ensure_no_running_sessions() -> Result<()> {
    // An idle daemon does not block an update: once the binary is replaced it
    // notices the change and restarts itself (see `binary_watch`). Only an
    // actually running session keeps the old binary in use.
    let busy = busy_profiles(daemon_sessions());
    if busy.is_empty() {
        return Ok(());
    }
    Err(Error::Update(format!(
        "cannot update while a hyprmcsr session is running (profile(s): {}); end the session first",
        busy.join(", ")
    )))
}

/// Profiles that must block an update. A daemon that does not answer counts as
/// busy because its session state is unknown.
fn busy_profiles(
    sessions: impl IntoIterator<Item = (String, Option<SessionStatus>)>,
) -> Vec<String> {
    sessions
        .into_iter()
        .filter(|(_, status)| !matches!(status, Some(SessionStatus::Stopped)))
        .map(|(profile, _)| profile)
        .collect()
}

/// Queries every reachable per-profile daemon for its session state.
fn daemon_sessions() -> Vec<(String, Option<SessionStatus>)> {
    let env = crate::paths::Env::from_process();
    let Ok(profiles) = crate::paths::list_profiles(&env) else {
        return Vec::new();
    };
    profiles
        .into_iter()
        .filter_map(|profile| {
            let paths = crate::paths::Paths::discover(Some(&profile), env.clone()).ok()?;
            let socket = paths.socket_path();
            if !crate::client::is_running(&socket) {
                return None;
            }
            let status = crate::client::request::<DaemonStatus>(
                &socket,
                &Request::DaemonStatus {},
                Duration::from_secs(2),
            )
            .ok()
            .map(|report| report.session.status);
            Some((profile, status))
        })
        .collect()
}

fn update_download_dir() -> Result<PathBuf> {
    let env = crate::paths::Env::from_process();
    Ok(env.cache_root()?.join("updates"))
}

fn shell_quote(path: &Path) -> String {
    let text = path.display().to_string();
    if text
        .chars()
        .all(|char| char.is_ascii_alphanumeric() || matches!(char, '/' | '.' | '_' | '-' | '+'))
    {
        return text;
    }
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn check_cache_path() -> Option<PathBuf> {
    crate::paths::Env::from_process()
        .cache_root()
        .ok()
        .map(|root| root.join("update-check.json"))
}

fn check_signature(options: &CheckOptions) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}",
        crate::version::information().version,
        repo_slug(options),
        options.include_prerelease,
        options.pin.as_deref().unwrap_or_default(),
        options.skip.as_deref().unwrap_or_default(),
        std::env::consts::ARCH
    )
}

fn load_cached_check(options: &CheckOptions) -> Option<CheckReport> {
    let path = check_cache_path()?;
    let text = fs::read_to_string(path).ok()?;
    let cached: CachedCheck = serde_json::from_str(&text).ok()?;
    if now_secs().saturating_sub(cached.checked_at) > CHECK_CACHE_TTL_SECS {
        return None;
    }
    (cached.signature == check_signature(options)).then_some(cached.report)
}

fn store_cached_check(options: &CheckOptions, report: &CheckReport) {
    let Some(path) = check_cache_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let cached = CachedCheck {
        checked_at: now_secs(),
        signature: check_signature(options),
        report: report.clone(),
    };
    if let Ok(bytes) = serde_json::to_vec(&cached) {
        let _ = fs::write(path, bytes);
    }
}

/// Legacy entry point retained for `hyprmcsr update` and the packaging hook.
/// It updates a source checkout (or tarball when `HYPRMCSR_UPDATE_REPO` is set)
/// and otherwise applies the detected install kind.
pub fn update(repo_dir: Option<PathBuf>) -> Result<UpdateResult> {
    if let Some(repo) = repo_dir.or_else(default_repo_dir) {
        if repo.join(".git").is_dir() && find_command("git").is_some() {
            return update_git_checkout(&repo);
        }
        return update_tarball(&repo);
    }
    let report = apply(&ApplyOptions::default())?;
    Ok(UpdateResult {
        method: report.method,
        version: report.version,
    })
}

fn update_git_checkout(repo: &Path) -> Result<UpdateResult> {
    let dirty = run_capture(repo, &["status", "--porcelain"])?;
    if !dirty.trim().is_empty() {
        return Err(Error::Update(format!(
            "cannot update {}: the worktree has local changes; commit or stash them first",
            repo.display()
        )));
    }
    run(repo, &["fetch", "--tags", "origin"])?;
    let tags = run_capture(repo, &["tag", "--sort=-v:refname"])?;
    let latest = tags
        .lines()
        .map(str::trim)
        .find(|tag| !tag.is_empty())
        .ok_or_else(|| Error::Update("no git tag found".to_string()))?;
    run(repo, &["checkout", latest])?;
    Ok(UpdateResult {
        method: "git".to_string(),
        version: latest.trim_start_matches('v').to_string(),
    })
}

fn update_tarball(repo: &Path) -> Result<UpdateResult> {
    let Some(repository) = env_value("HYPRMCSR_UPDATE_REPO") else {
        return Err(Error::Update(
            "not a git checkout; set HYPRMCSR_UPDATE_REPO=owner/repo to enable verified tarball updates"
                .to_string(),
        ));
    };
    let http = ReqwestHttp::new()?;
    let releases = fetch_releases(&http, &repository)?;
    let target = select_release(&releases, false, None, None)
        .ok_or_else(|| Error::Update(format!("no release found in {repository}")))?;
    let asset = target.asset_for(AssetKind::Tarball, std::env::consts::ARCH)?;
    let checksums = fetch_checksums(&http, target)?;
    let expected = expected_checksum(&checksums, asset)?;
    let temp = std::env::temp_dir().join(format!("hyprmcsr-update-{}.tar.gz", std::process::id()));
    install::download_verified(&http, asset, expected, &temp)?;
    let status = Command::new("tar")
        .arg("-xzf")
        .arg(&temp)
        .arg("-C")
        .arg(repo)
        .arg("--strip-components=1")
        .status()
        .map_err(|err| Error::Update(format!("cannot run tar: {err}")))?;
    let _ = fs::remove_file(&temp);
    if !status.success() {
        return Err(Error::Update("tar extraction failed".to_string()));
    }
    Ok(UpdateResult {
        method: "tarball".to_string(),
        version: release_version(target),
    })
}

fn run(repo: &Path, args: &[&str]) -> Result<()> {
    let status = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .stdin(Stdio::null())
        .status()
        .map_err(|err| Error::Update(format!("cannot run git: {err}")))?;
    if !status.success() {
        return Err(Error::Update(format!("git {} failed", args.join(" "))));
    }
    Ok(())
}

fn run_capture(repo: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| Error::Update(format!("cannot run git: {err}")))?;
    if !output.status.success() {
        return Err(Error::Update(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn default_repo_dir() -> Option<PathBuf> {
    if let Some(repo) = env_value("HYPRMCSR_REPO") {
        let repo = PathBuf::from(repo);
        if repo.is_dir() {
            return Some(repo);
        }
    }
    let exe = std::env::current_exe().ok()?;
    for ancestor in exe.ancestors().take(6) {
        if ancestor.join(".git").exists() {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::update::http::HttpResponse;

    struct MockHttp {
        routes: BTreeMap<String, Vec<u8>>,
    }

    impl MockHttp {
        fn new(routes: Vec<(&str, &str)>) -> Self {
            Self {
                routes: routes
                    .into_iter()
                    .map(|(url, body)| (url.to_string(), body.as_bytes().to_vec()))
                    .collect(),
            }
        }
    }

    impl Http for MockHttp {
        fn get(&self, url: &str) -> Result<HttpResponse> {
            match self.routes.get(url) {
                Some(body) => Ok(HttpResponse {
                    status: 200,
                    body: body.clone(),
                    rate_limit_remaining: Some(100),
                }),
                None => Ok(HttpResponse {
                    status: 404,
                    body: Vec::new(),
                    rate_limit_remaining: Some(100),
                }),
            }
        }
    }

    const REPO: &str = "Igelway/hyprmcsr-gui";

    fn releases_json(asset_name: &str, asset_url: &str, checksum_url: &str) -> String {
        format!(
            r#"[{{
              "tag_name": "v99.0.0",
              "draft": false,
              "prerelease": false,
              "html_url": "https://github.com/{REPO}/releases/tag/v99.0.0",
              "assets": [
                {{"name": "{asset_name}", "browser_download_url": "{asset_url}"}},
                {{"name": "SHA256SUMS", "browser_download_url": "{checksum_url}"}}
              ]
            }}]"#
        )
    }

    #[test]
    fn check_json_reports_current_latest_and_availability() {
        let api = format!("https://api.github.com/repos/{REPO}/releases?per_page=30");
        let http = MockHttp::new(vec![(
            &api,
            &releases_json(
                "hyprmcsr-99.0.0-x86_64.AppImage",
                "https://example.com/a.AppImage",
                "https://example.com/SHA256SUMS",
            ),
        )]);
        let repo = tempfile::tempdir().unwrap();
        let options = CheckOptions {
            repo: Some(REPO.to_string()),
            repo_dir: Some(repo.path().to_path_buf()),
            ..CheckOptions::default()
        };

        let report = check_with(&http, &options).unwrap();
        let value = serde_json::to_value(&report).unwrap();

        assert_eq!(value["latest"], "99.0.0");
        assert_eq!(value["available"], true);
        assert_eq!(value["install_kind"]["kind"], "git");
        assert!(value["current"].is_string());
        assert_eq!(value["checksum_asset"], true);
    }

    #[test]
    fn only_a_running_session_blocks_an_update() {
        let sessions = vec![
            ("idle".to_string(), Some(SessionStatus::Stopped)),
            ("running".to_string(), Some(SessionStatus::Running)),
            ("starting".to_string(), Some(SessionStatus::Starting)),
            ("stopping".to_string(), Some(SessionStatus::Stopping)),
            ("silent".to_string(), None),
        ];
        assert_eq!(
            busy_profiles(sessions),
            vec!["running", "starting", "stopping", "silent"]
        );
        assert!(
            busy_profiles([("idle".to_string(), Some(SessionStatus::Stopped))]).is_empty(),
            "an idle daemon must not block the update"
        );
    }

    #[test]
    fn apply_appimage_downloads_verifies_and_replaces_atomically() {
        let archive_name = format!("hyprmcsr-99.0.0-{}.AppImage", std::env::consts::ARCH);
        let archive_url = "https://example.com/hyprmcsr.AppImage";
        let checksum_url = "https://example.com/SHA256SUMS";
        let api = format!("https://api.github.com/repos/{REPO}/releases?per_page=30");
        let checksum = format!("{}  {archive_name}\n", sha256::hex(b"new-binary"));
        let http = MockHttp::new(vec![
            (
                &api,
                &releases_json(&archive_name, archive_url, checksum_url),
            ),
            (archive_url, "new-binary"),
            (checksum_url, &checksum),
        ]);
        let temp = tempfile::tempdir().unwrap();
        let appimage = temp.path().join("hyprmcsr.AppImage");
        fs::write(&appimage, b"old-binary").unwrap();

        let release: Release = serde_json::from_str::<Vec<Release>>(&releases_json(
            &archive_name,
            archive_url,
            checksum_url,
        ))
        .unwrap()
        .remove(0);
        let report = apply_appimage(&http, &appimage, &release, "99.0.0").unwrap();

        assert!(report.changed);
        assert_eq!(fs::read(&appimage).unwrap(), b"new-binary");
        let backup = PathBuf::from(report.backup.unwrap());
        assert_eq!(fs::read(backup).unwrap(), b"old-binary");
    }

    #[test]
    fn apply_appimage_refuses_without_a_checksum_asset() {
        let archive_name = format!("hyprmcsr-99.0.0-{}.AppImage", std::env::consts::ARCH);
        let release: Release = serde_json::from_str::<Vec<Release>>(&format!(
            r#"[{{
              "tag_name": "v99.0.0",
              "assets": [
                {{"name": "{archive_name}", "browser_download_url": "https://example.com/a.AppImage"}}
              ]
            }}]"#
        ))
        .unwrap()
        .remove(0);
        let temp = tempfile::tempdir().unwrap();
        let appimage = temp.path().join("hyprmcsr.AppImage");
        fs::write(&appimage, b"old-binary").unwrap();
        let http = MockHttp::new(vec![("https://example.com/a.AppImage", "new-binary")]);

        assert!(apply_appimage(&http, &appimage, &release, "99.0.0").is_err());
        assert_eq!(fs::read(&appimage).unwrap(), b"old-binary");
    }
}
