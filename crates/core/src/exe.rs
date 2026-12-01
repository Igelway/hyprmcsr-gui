use std::path::PathBuf;

/// Path of the running executable with Linux's `/proc/self/exe` `" (deleted)"`
/// suffix removed.
///
/// The kernel appends that suffix when the running inode is unlinked, which
/// happens when a new build is installed over the binary of a live daemon
/// (`/proc/pid/exe` is a magic symlink; see `proc_pid_exe(5)`). The suffix is
/// not a valid path component and must never reach a Prism wrapper command, a
/// Hyprland bind or a child environment.
pub fn current_exe() -> Option<PathBuf> {
    std::env::current_exe().ok().map(strip_deleted_suffix)
}

fn strip_deleted_suffix(exe: PathBuf) -> PathBuf {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        const SUFFIX: &[u8] = b" (deleted)";
        if exe.exists() {
            return exe;
        }
        if let Some(stripped) = exe.as_os_str().as_bytes().strip_suffix(SUFFIX) {
            return PathBuf::from(OsStr::from_bytes(stripped));
        }
    }
    exe
}

#[cfg(all(test, any(target_os = "linux", target_os = "android")))]
mod tests {
    use super::strip_deleted_suffix;
    use std::path::{Path, PathBuf};

    fn deleted(path: &Path) -> PathBuf {
        let mut name = path.as_os_str().to_owned();
        name.push(" (deleted)");
        PathBuf::from(name)
    }

    #[test]
    fn strips_kernel_suffix_when_original_path_exists() {
        let dir = tempfile::TempDir::new().unwrap();
        let exe = dir.path().join("hyprmcsr");
        std::fs::write(&exe, b"").unwrap();
        assert_eq!(strip_deleted_suffix(deleted(&exe)), exe);
    }

    #[test]
    fn strips_kernel_suffix_even_without_replacement() {
        let dir = tempfile::TempDir::new().unwrap();
        let exe = dir.path().join("hyprmcsr");
        assert_eq!(strip_deleted_suffix(deleted(&exe)), exe);
    }

    #[test]
    fn keeps_a_real_file_named_with_the_suffix() {
        let dir = tempfile::TempDir::new().unwrap();
        let exe = dir.path().join("hyprmcsr (deleted)");
        std::fs::write(&exe, b"").unwrap();
        assert_eq!(strip_deleted_suffix(exe.clone()), exe);
    }

    #[test]
    fn leaves_other_paths_alone() {
        let dir = tempfile::TempDir::new().unwrap();
        let exe = dir.path().join("hyprmcsr");
        assert_eq!(strip_deleted_suffix(exe.clone()), exe);
    }
}
