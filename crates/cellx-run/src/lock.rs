//! The owner file `~$name.cellx` next to a project, like Excel's `~$Book.xlsx`.
//!
//! A run holds an **exclusive** OS lock on it for as long as it works on the
//! project; the app (from step 3 of the design) holds a **shared** lock while
//! the project is open. So a run can tell, without reading anything:
//! - exclusive lock taken: nobody else has the project;
//! - only a shared lock possible: the app has it open;
//! - no lock at all: another run has it.
//!
//! The OS drops a lock when its process dies, so a file left behind by a
//! crash does not block anyone; it is only overwritten.

use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

/// `dir/~$name.cellx` for `dir/name.cellx`.
pub fn owner_path(project: &Path) -> PathBuf {
    let name = project.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "project.cellx".into());
    project.with_file_name(format!("~${name}"))
}

/// Who holds the project, for people who look at the file.
#[derive(Serialize)]
struct OwnerInfo<'a> {
    kind: &'a str,
    user: String,
    computer: String,
    pid: u32,
    started_at_ms: u64,
}

fn env_first(names: &[&str]) -> String {
    names.iter().find_map(|n| std::env::var(n).ok().filter(|v| !v.is_empty())).unwrap_or_default()
}

/// The exclusive lock of a run. Dropping it releases the lock and removes
/// the file.
#[derive(Debug)]
pub struct OwnerLock {
    file: Option<File>,
    path: PathBuf,
}

impl Drop for OwnerLock {
    fn drop(&mut self) {
        if let Some(file) = self.file.take() {
            let _ = file.unlock();
            drop(file);
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[derive(Debug)]
pub enum Acquired {
    /// Nobody else has the project.
    Owner(OwnerLock),
    /// The app has it open.
    OpenInApp,
    /// Another run is working on it.
    OtherRun,
}

fn open(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path)
}

/// Takes the project for a run.
pub fn acquire(project: &Path) -> std::io::Result<Acquired> {
    let path = owner_path(project);
    let mut file = open(&path)?;
    match file.try_lock() {
        Ok(()) => {
            let info = OwnerInfo {
                kind: "run",
                user: env_first(&["USER", "USERNAME", "LOGNAME"]),
                computer: env_first(&["COMPUTERNAME", "HOSTNAME"]),
                pid: std::process::id(),
                started_at_ms: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
            };
            file.set_len(0)?;
            file.seek(SeekFrom::Start(0))?;
            file.write_all(&serde_json::to_vec(&info).unwrap_or_default())?;
            file.flush()?;
            Ok(Acquired::Owner(OwnerLock { file: Some(file), path }))
        }
        Err(std::fs::TryLockError::WouldBlock) => {
            // A shared lock is possible only while no run holds it exclusively.
            let probe = open(&path)?;
            match probe.try_lock_shared() {
                Ok(()) => {
                    let _ = probe.unlock();
                    Ok(Acquired::OpenInApp)
                }
                Err(std::fs::TryLockError::WouldBlock) => Ok(Acquired::OtherRun),
                Err(std::fs::TryLockError::Error(e)) => Err(e),
            }
        }
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

/// The app's hold on an open project (a shared lock). Dropping it releases it.
#[derive(Debug)]
pub struct AppHold {
    _file: File,
}

/// Holds the project for the app while it is open. `None` when a run is
/// working on it right now (the app opens it anyway and says so).
pub fn hold_for_app(project: &Path) -> std::io::Result<Option<AppHold>> {
    let file = open(&owner_path(project))?;
    match file.try_lock_shared() {
        Ok(()) => Ok(Some(AppHold { _file: file })),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> PathBuf {
        let dir = cellx_core::project::new_work_dir().unwrap();
        dir.join("매출.cellx")
    }

    #[test]
    fn owner_file_name() {
        assert_eq!(owner_path(Path::new("/d/매출.cellx")), PathBuf::from("/d/~$매출.cellx"));
    }

    #[test]
    fn a_second_run_and_the_app_are_told_apart() {
        let p = project();
        let first = match acquire(&p).unwrap() {
            Acquired::Owner(l) => l,
            other => panic!("{other:?}"),
        };
        let text = std::fs::read_to_string(owner_path(&p)).unwrap();
        assert!(text.contains("\"kind\":\"run\"") && text.contains(&std::process::id().to_string()), "{text}");
        assert!(matches!(acquire(&p).unwrap(), Acquired::OtherRun));
        assert!(hold_for_app(&p).unwrap().is_none(), "the app sees the run");
        drop(first);
        assert!(!owner_path(&p).exists(), "released and removed");

        let app = hold_for_app(&p).unwrap().expect("free again");
        assert!(matches!(acquire(&p).unwrap(), Acquired::OpenInApp));
        drop(app);
        assert!(matches!(acquire(&p).unwrap(), Acquired::Owner(_)));
    }

    #[test]
    fn a_file_left_behind_without_a_lock_is_taken_over() {
        let p = project();
        std::fs::write(owner_path(&p), "{\"kind\":\"run\",\"pid\":1}").unwrap();
        assert!(matches!(acquire(&p).unwrap(), Acquired::Owner(_)));
    }
}
