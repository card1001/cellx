//! Run history: one JSON line per run in the app data folder.
//!
//! `runs/<project key>/<report id>.jsonl`, where the project key is a short
//! hash of the project's full path: report ids are only unique within one
//! project, and two projects may both have a report called `daily`. The
//! newest [`KEEP`] runs of each report are kept. No data values are written.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::runner::RunRecord;

/// Runs kept per report.
pub const KEEP: usize = 200;

/// The app's data folder (where Tauri puts it for `com.card1001.cellx`), or
/// `CELLX_DATA_DIR` when set.
pub fn default_data_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CELLX_DATA_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let home = || std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library").join("Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()).map(PathBuf::from).or_else(|| home().map(|h| h.join(".local").join("share")))
    };
    base.map(|b| b.join("com.card1001.cellx"))
}

/// A short, stable key for a project path.
pub fn project_key(project: &Path) -> String {
    let full = std::path::absolute(project).unwrap_or_else(|_| project.to_path_buf());
    let digest = Sha256::digest(full.to_string_lossy().as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// The history file of one report.
pub fn history_file(data_dir: &Path, project: &Path, report_id: &str) -> PathBuf {
    data_dir.join("runs").join(project_key(project)).join(format!("{report_id}.jsonl"))
}

/// Adds a run and drops the oldest beyond [`KEEP`].
pub fn append(data_dir: &Path, record: &RunRecord) -> std::io::Result<()> {
    let path = history_file(data_dir, Path::new(&record.project), &record.report_id);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut line = serde_json::to_string(record).map_err(std::io::Error::other)?;
    line.push('\n');
    {
        let mut f = OpenOptions::new().create(true).append(true).open(&path)?;
        f.write_all(line.as_bytes())?;
    }
    let text = fs::read_to_string(&path)?;
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.len() > KEEP {
        let kept = lines[lines.len() - KEEP..].join("\n") + "\n";
        let tmp = path.with_extension("jsonl-tmp");
        fs::write(&tmp, kept)?;
        fs::rename(&tmp, &path)?;
    }
    Ok(())
}

/// The newest `limit` runs of a report, newest first. Lines that cannot be
/// read (from a newer version, or cut short) are skipped.
pub fn read(data_dir: &Path, project: &Path, report_id: &str, limit: usize) -> Vec<RunRecord> {
    let Ok(text) = fs::read_to_string(history_file(data_dir, project, report_id)) else {
        return Vec::new();
    };
    text.lines().rev().filter_map(|l| serde_json::from_str(l).ok()).take(limit).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::{RunRecord, RunStatus};

    #[test]
    fn keeps_the_newest_runs_and_skips_bad_lines() {
        let dir = cellx_core::project::new_work_dir().unwrap();
        let project = dir.join("p.cellx");
        let mut record = RunRecord::new(&project, "manual", false);
        record.report_id = "daily".into();
        for i in 0..(KEEP + 5) {
            record.run_id = format!("run-{i}");
            record.status = if i % 2 == 0 { RunStatus::Succeeded } else { RunStatus::Failed };
            append(&dir, &record).unwrap();
        }
        let file = history_file(&dir, &project, "daily");
        assert_eq!(fs::read_to_string(&file).unwrap().lines().count(), KEEP);
        let mut f = OpenOptions::new().append(true).open(&file).unwrap();
        f.write_all(b"{not json\n").unwrap();
        let newest = read(&dir, &project, "daily", 3);
        assert_eq!(newest.iter().map(|r| r.run_id.as_str()).collect::<Vec<_>>(), [
            format!("run-{}", KEEP + 4),
            format!("run-{}", KEEP + 3),
            format!("run-{}", KEEP + 2)
        ]);
        assert!(read(&dir, &dir.join("other.cellx"), "daily", 3).is_empty(), "another project's history is apart");
    }
}
