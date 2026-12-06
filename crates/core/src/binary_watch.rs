//! Detects that the running hyprmcsr executable was replaced on disk.
//!
//! The per-profile daemon is long-lived: after `cargo build --release`, an
//! AppImage update or a package update the process keeps running the old
//! binary. A [`BinaryWatch`] polls the executable's metadata and reports a
//! stable replacement, which lets the daemon restart itself (see
//! `docs/DAEMON.md`).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use std::os::unix::fs::MetadataExt;

/// How long the new stamp must stay unchanged before it counts as a finished
/// build or download.
pub const SETTLE: Duration = Duration::from_secs(2);

/// Identity of an executable file. A rename replacement keeps the size and
/// can keep the mtime, but never the inode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Stamp {
    dev: u64,
    ino: u64,
    size: u64,
    mtime_ns: i128,
}

/// The file whose replacement the daemon should notice. `$APPIMAGE` when the
/// process runs from an AppImage (the running exe lives in a temporary mount
/// that never changes), otherwise the executable path read once at startup.
///
/// On Linux `/proc/self/exe` gains a trailing ` (deleted)` after the file was
/// replaced. Call this at startup and keep the result; re-resolving it later
/// would watch a path that no longer exists. The suffix is stripped
/// defensively for callers that resolve later.
pub fn watched_path() -> Option<PathBuf> {
    if let Some(appimage) = std::env::var_os("APPIMAGE") {
        if !appimage.is_empty() {
            return Some(PathBuf::from(appimage));
        }
    }
    let exe = std::env::current_exe().ok()?;
    Some(strip_deleted(exe))
}

fn strip_deleted(path: PathBuf) -> PathBuf {
    const SUFFIX: &str = " (deleted)";
    match path.to_str().and_then(|text| text.strip_suffix(SUFFIX)) {
        Some(stripped) => PathBuf::from(stripped),
        None => path,
    }
}

/// Current stamp of `path`, or `None` while the file is missing (for example
/// during an atomic rename or a package upgrade).
pub fn stamp(path: &Path) -> Option<Stamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(Stamp {
        dev: metadata.dev(),
        ino: metadata.ino(),
        size: metadata.size(),
        mtime_ns: i128::from(metadata.mtime()) * 1_000_000_000 + i128::from(metadata.mtime_nsec()),
    })
}

/// Watches one executable for a stable replacement.
#[derive(Debug)]
pub struct BinaryWatch {
    path: PathBuf,
    original: Stamp,
    candidate: Option<(Stamp, Instant)>,
}

impl BinaryWatch {
    /// Starts watching `path`. `None` when the file cannot be stamped (the
    /// feature stays off).
    pub fn new(path: impl Into<PathBuf>) -> Option<Self> {
        let path = path.into();
        let original = stamp(&path)?;
        Some(Self {
            path,
            original,
            candidate: None,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns `true` once the current stamp differs from the original **and**
    /// stayed identical for at least [`SETTLE`]. A missing file is never a
    /// change: it may be mid-rename. `now` is a parameter so tests do not have
    /// to sleep.
    pub fn poll(&mut self, now: Instant) -> bool {
        let Some(current) = stamp(&self.path) else {
            self.candidate = None;
            return false;
        };
        if current == self.original {
            self.candidate = None;
            return false;
        }
        match self.candidate {
            Some((candidate, since)) if candidate == current => {
                now.saturating_duration_since(since) >= SETTLE
            }
            _ => {
                self.candidate = Some((current, now));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write(path: &Path, content: &[u8]) {
        fs::write(path, content).unwrap();
    }

    #[test]
    fn unchanged_file_is_not_a_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hyprmcsr");
        write(&path, b"binary");
        let mut watch = BinaryWatch::new(&path).expect("watch starts");

        let now = Instant::now();
        assert!(!watch.poll(now));
        assert!(!watch.poll(now + SETTLE * 2));
    }

    #[test]
    fn rewritten_file_is_reported_after_settle() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hyprmcsr");
        write(&path, b"old");
        let mut watch = BinaryWatch::new(&path).expect("watch starts");

        let now = Instant::now();
        write(&path, b"new binary");
        assert!(!watch.poll(now), "reported before the settle window");
        assert!(!watch.poll(now + SETTLE / 2), "reported early");
        assert!(watch.poll(now + SETTLE), "not reported after the settle");
    }

    #[test]
    fn changing_again_inside_the_settle_window_restarts_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hyprmcsr");
        write(&path, b"old");
        let mut watch = BinaryWatch::new(&path).expect("watch starts");

        let now = Instant::now();
        write(&path, b"first");
        assert!(!watch.poll(now));

        write(&path, b"second");
        assert!(!watch.poll(now + Duration::from_secs(1)));
        assert!(
            !watch.poll(now + Duration::from_secs(2)),
            "window did not restart"
        );
        assert!(watch.poll(now + Duration::from_secs(3)));
    }

    #[test]
    fn deleted_file_is_not_a_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hyprmcsr");
        write(&path, b"binary");
        let mut watch = BinaryWatch::new(&path).expect("watch starts");

        let now = Instant::now();
        fs::remove_file(&path).unwrap();
        assert!(!watch.poll(now));
        assert!(!watch.poll(now + SETTLE * 2));
    }

    #[test]
    fn rename_replacement_is_detected_by_inode() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hyprmcsr");
        write(&path, b"old!");
        let original = fs::metadata(&path).unwrap();
        let modified = original.modified().unwrap();
        let mut watch = BinaryWatch::new(&path).expect("watch starts");

        let replacement = dir.path().join("hyprmcsr.new");
        write(&replacement, b"new!");
        fs::File::open(&replacement)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        fs::rename(&replacement, &path).unwrap();

        let replacement_meta = fs::metadata(&path).unwrap();
        assert_eq!(replacement_meta.len(), original.len());
        assert_ne!(replacement_meta.ino(), original.ino());

        let now = Instant::now();
        assert!(!watch.poll(now));
        assert!(watch.poll(now + SETTLE));
    }
}
