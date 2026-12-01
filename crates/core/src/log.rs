use std::fs;
use std::path::Path;

use crate::error::{Error, Result};
use crate::paths::Paths;
use crate::protocol::LogTailReport;

pub fn tail(paths: &Paths, file: &str, lines: Option<u32>) -> Result<LogTailReport> {
    let lines = lines.unwrap_or(200) as usize;
    let log_dir = paths.log_dir()?;
    let name = Path::new(file)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| Error::Invalid("invalid log file".to_string()))?;
    let content = fs::read_to_string(log_dir.join(name)).unwrap_or_default();
    let collected: Vec<String> = content
        .lines()
        .rev()
        .take(lines)
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    Ok(LogTailReport { lines: collected })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::Env;

    #[test]
    fn tails_the_newest_lines_from_the_log_directory() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let env = Env {
            config_home: Some(root.join("cfg")),
            home: Some(root.join("home")),
            runtime_dir: Some(root.join("run")),
            cache_home: Some(root.join("cache")),
            data_home: Some(root.join("data")),
            uid: 1000,
            profile: None,
        };
        let paths = Paths::discover(Some("main"), env).unwrap();
        let log_dir = paths.log_dir().unwrap();
        fs::create_dir_all(&log_dir).unwrap();
        fs::write(log_dir.join("daemon.log"), "one\ntwo\nthree\n").unwrap();

        let report = tail(&paths, "../daemon.log", Some(2)).unwrap();
        assert_eq!(report.lines, vec!["two", "three"]);
    }
}
