//! Folders for a running CellX's working files: a project's unpacked data and
//! what DuckDB spills. They hold the user's data, so each is removed when its
//! last user is done with it, and [`sweep`] removes what a crash left behind.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::error::Result;

/// Held locked while the folder is in use; the system unlocks it when the
/// process ends, however it ends.
const LOCK: &str = "in-use.lock";
/// Folders of versions without the lock file go once they are this old.
const OLD: Duration = Duration::from_secs(7 * 24 * 3600);

/// A working folder, removed with everything in it when dropped.
#[derive(Debug)]
pub struct WorkDir {
    path: PathBuf,
    lock: Option<File>,
}

impl WorkDir {
    /// A folder for a project's data file.
    pub fn new() -> Result<Self> {
        Self::at(crate::project::new_work_dir()?)
    }

    /// Takes over a folder that was just made.
    pub(crate) fn at(path: PathBuf) -> Result<Self> {
        let lock = File::create(path.join(LOCK))?;
        // A file system without locks only loses the sweep's early removal.
        let lock = lock.try_lock().is_ok().then_some(lock);
        Ok(WorkDir { path, lock })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        // Windows does not remove a file that is open.
        self.lock = None;
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// `<temp>/cellx`, where the project folders are.
pub(crate) fn root() -> PathBuf {
    std::env::temp_dir().join("cellx")
}

/// Makes a folder that other users of the computer cannot read.
pub(crate) fn create_private(dir: &Path) -> std::io::Result<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)
}

/// A name no other folder of this or another process has.
pub(crate) fn unique_name() -> String {
    // Two threads can read the same time.
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{}-{nanos}-{count}", std::process::id())
}

/// Removes the working folders of CellX processes that ended without doing so.
/// Returns how many were removed.
pub fn sweep() -> usize {
    let temp = std::env::temp_dir();
    let spills = list(&temp).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("cellx-spill-")));
    list(&root()).chain(spills).filter(|p| abandoned(p, OLD) && fs::remove_dir_all(p).is_ok()).count()
}

fn list(dir: &Path) -> impl Iterator<Item = PathBuf> {
    // `file_type` does not follow links: a link is never swept.
    fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path())
}

/// Whether no process uses the folder any more.
fn abandoned(dir: &Path, old: Duration) -> bool {
    match File::options().write(true).open(dir.join(LOCK)) {
        // Being made at this moment, it has a lock file that is not locked yet.
        Ok(f) => f.try_lock().is_ok() && age(&dir.join(LOCK)) > Duration::from_secs(60),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let newest = list_files(dir).map(|p| age(&p)).chain([age(dir)]).min().unwrap_or_default();
            // DuckDB locks an open database: an older CellX may still run.
            newest > old && !dir.join("data.duckdb").exists_and_open()
        }
        Err(_) => false,
    }
}

fn list_files(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
}

fn age(path: &Path) -> Duration {
    fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).unwrap_or_default()
}

trait OpenElsewhere {
    fn exists_and_open(&self) -> bool;
}

impl OpenElsewhere for PathBuf {
    fn exists_and_open(&self) -> bool {
        self.exists() && duckdb::Connection::open(self).is_err()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_work_dir_goes_with_its_owner() {
        let d = WorkDir::new().unwrap();
        let path = d.path().to_path_buf();
        fs::write(path.join("data.duckdb"), "x").unwrap();
        assert!(!abandoned(&path, Duration::ZERO), "in use");
        drop(d);
        assert!(!path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn others_cannot_read_a_work_dir() {
        use std::os::unix::fs::PermissionsExt;
        let d = WorkDir::new().unwrap();
        assert_eq!(fs::metadata(d.path()).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn only_folders_nobody_uses_are_abandoned() {
        let make = || crate::project::new_work_dir().unwrap();
        // Left by a crash: the lock file is there, and nobody holds it.
        let crashed = make();
        let lock = File::create(crashed.join(LOCK)).unwrap();
        assert!(!abandoned(&crashed, OLD), "it may be being made");
        lock.set_modified(SystemTime::now() - Duration::from_secs(120)).unwrap();
        assert!(abandoned(&crashed, OLD));
        lock.try_lock().unwrap();
        assert!(!abandoned(&crashed, OLD), "in use");
        // Left by a version without lock files.
        let legacy = make();
        fs::write(legacy.join("note"), "x").unwrap();
        assert!(!abandoned(&legacy, OLD));
        std::thread::sleep(Duration::from_millis(20));
        assert!(abandoned(&legacy, Duration::from_millis(5)));
        for d in [crashed, legacy] {
            fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn a_project_leaves_no_data_behind() {
        use crate::project::{open_project, save_project};
        let out = WorkDir::new().unwrap();
        let file = out.path().join("p.cellx");
        let csv = out.path().join("t.csv");
        fs::write(&csv, "a\n1\n2\n").unwrap();
        let mut wb = crate::Workbook::new().unwrap();
        wb.import_data(&csv, "t").unwrap();
        save_project(&mut wb, &file).unwrap();
        let saved = wb.data_path().unwrap().parent().unwrap().to_path_buf();
        assert!(saved.join("data.duckdb").exists());

        let mut opened = open_project(&file).unwrap();
        let work = opened.data_path().unwrap().parent().unwrap().to_path_buf();
        // A long job's own connection keeps the data until it is done.
        let job = opened.data().share().unwrap();
        drop(opened);
        assert!(work.join("data.duckdb").exists());
        drop(job);
        assert!(!work.exists());

        // Saving again still finds the file, and closing removes it.
        save_project(&mut wb, &file).unwrap();
        drop(wb);
        assert!(!saved.exists());
    }
}
