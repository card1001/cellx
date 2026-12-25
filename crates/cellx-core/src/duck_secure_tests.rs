use std::path::PathBuf;
use std::sync::atomic::Ordering;

use super::*;
use crate::crypt::Password;
use crate::data::DataStore;
use crate::project;
use crate::tempdir::WorkDir;
use crate::value::Scalar;
use crate::workbook::Workbook;

const MARK: &str = "CELLX-SECRET-ROW";

fn secret_sql(rows: u32) -> String {
    // Not compressible, so that a spill holds it as it is.
    format!("SELECT i AS id, '{MARK}' || i || md5(i::VARCHAR) || md5((i + 1)::VARCHAR) AS name FROM range({rows}) t(i)")
}

fn protected_book(rows: u32) -> Workbook {
    let mut wb = Workbook::new().unwrap();
    wb.set_password(Some(Password::new("암호"))).unwrap();
    wb.data().create_table_from_sql("고객", &secret_sql(rows)).unwrap();
    wb
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() { out.extend(files_under(&path)) } else { out.push(path) }
    }
    out
}

/// The files under `dir` that hold the marker, as UTF-8 or UTF-16.
fn leaks(dir: &Path) -> Vec<String> {
    let wide: Vec<u8> = MARK.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let has = |bytes: &[u8], mark: &[u8]| bytes.windows(mark.len()).any(|w| w == mark);
    files_under(dir)
        .into_iter()
        .filter(|p| std::fs::read(p).is_ok_and(|b| has(&b, MARK.as_bytes()) || has(&b, &wide)))
        .map(|p| p.strip_prefix(dir).unwrap().display().to_string())
        .collect()
}

#[test]
fn encrypted_files_get_random_numbers_from_the_system() {
    let dir = WorkDir::new().unwrap();
    let key = FileKey::random().unwrap();
    let before = RANDOM_CALLS.load(Ordering::Relaxed);
    let (conn, _db) = open(None).unwrap();
    attach_working_file(&conn, &dir.path().join("d.duckdb"), &key).unwrap();
    conn.execute_batch("CREATE TABLE t AS SELECT range AS i FROM range(100000); CHECKPOINT;").unwrap();
    assert!(RANDOM_CALLS.load(Ordering::Relaxed) > before, "DuckDB uses another source of random numbers");
    // Never the module DuckDB itself calls unsafe.
    let unsafe_module: bool = conn.query_row("SELECT current_setting('force_mbedtls_unsafe')::BOOLEAN", [], |r| r.get(0)).unwrap();
    assert!(!unsafe_module);
    let encrypted: bool = conn
        .query_row("SELECT encrypted FROM duckdb_databases() WHERE database_name = ?", [ATTACHED], |r| r.get(0))
        .unwrap();
    assert!(encrypted);
    assert_eq!(format!("{key:?}"), "FileKey(***)");
}

#[test]
fn the_file_opens_only_with_its_key() {
    let dir = WorkDir::new().unwrap();
    let path = dir.path().join("d.duckdb");
    let key = FileKey::random().unwrap();
    {
        let (conn, _db) = open(None).unwrap();
        attach_working_file(&conn, &path, &key).unwrap();
        conn.execute_batch("CREATE TABLE t AS SELECT 7 AS i;").unwrap();
    }
    assert!(DataStore::open(&path).is_err());
    let (conn, _db) = open(None).unwrap();
    let wrong = FileKey::random().unwrap();
    let e = attach_working_file(&conn, &path, &wrong).unwrap_err().to_string();
    assert!(!e.contains(wrong.as_str()) && !e.contains("ATTACH"), "{e}");
    attach_working_file(&conn, &path, &FileKey::parse(key.as_str().as_bytes()).unwrap()).unwrap();
    assert_eq!(conn.query_row("SELECT i FROM t", [], |r| r.get::<_, i32>(0)).unwrap(), 7);
    assert!(FileKey::parse(b"AAAA").is_err());
}

#[test]
fn a_protected_project_keeps_its_data_sheets() {
    let dir = WorkDir::new().unwrap();
    let path = dir.path().join("보호.cellx");
    let mut wb = protected_book(1000);
    wb.set_input(0, 1, 1, "=ROWS(고객[id])").unwrap();
    // Another connection sees the same tables.
    let mut job = wb.data().share().unwrap();
    project::save_project(&mut wb, &path).unwrap();
    assert_eq!(project::format_version_for(&wb), 4);
    job.create_table_from_sql("끝난 작업", "SELECT 1 AS a").unwrap_err();
    drop(job);
    let mut job = wb.data().share().unwrap();
    job.create_table_from_sql("작업", "SELECT 1 AS a").unwrap();
    drop(job);
    assert_eq!(wb.data().table_names().unwrap(), ["고객", "작업"]);
    project::save_project(&mut wb, &path).unwrap();
    assert!(crate::crypt::file_is_compound(&path));
    assert!(leaks(dir.path()).is_empty());

    assert!(matches!(project::open_project(&path), Err(CellxError::PasswordRequired)));
    assert!(matches!(project::open_project_with_password(&path, Some("x")), Err(CellxError::PasswordWrong)));
    let (mut back, _) = project::open_project_with_password(&path, Some("암호")).unwrap();
    assert_eq!(back.value(0, 1, 1).unwrap(), Scalar::Number(1000.0));
    let first_key = back.data_store().file_key().unwrap().as_str().to_string();

    // A new password: a new key. The old file still opens with the old one.
    back.set_password(Some(Password::new("새 암호"))).unwrap();
    assert_ne!(back.data_store().file_key().unwrap().as_str(), first_key);
    let second = dir.path().join("둘째.cellx");
    project::save_project(&mut back, &second).unwrap();
    drop(back);
    let (mut back, _) = project::open_project_with_password(&second, Some("새 암호")).unwrap();
    assert_eq!(back.data().table_info("고객").unwrap().row_count, 1000);

    // Without a password it is an ordinary project again.
    back.set_password(None).unwrap();
    assert!(back.data_store().file_key().is_none());
    let plain = dir.path().join("평문.cellx");
    project::save_project(&mut back, &plain).unwrap();
    let mut open = project::open_project(&plain).unwrap();
    assert_eq!(open.data().table_info("고객").unwrap().row_count, 1000);
    // And one with data can be given a password.
    open.set_password(Some(Password::new("암호"))).unwrap();
    assert_eq!(open.data().table_info("고객").unwrap().row_count, 1000);
    assert!(open.persist_data_to(&dir.path().join("밖.duckdb")).is_err());
}

#[test]
fn a_protected_xlsx_holds_the_data_sheets_too() {
    let dir = WorkDir::new().unwrap();
    let path = dir.path().join("보호.xlsx");
    let mut wb = protected_book(500);
    wb.save_xlsx_with_data_sheets(&path, None).unwrap();
    assert!(leaks(dir.path()).is_empty());
    let back = Workbook::open_xlsx_with_password(&path, Some("암호")).unwrap();
    assert_eq!(back.sheet_names().len(), 2);
    assert!(back.value(1, 2, 2).unwrap().to_string().starts_with(MARK));
    // A report of the open workbook is protected as well.
    let report = dir.path().join("보고서.xlsx");
    wb.write_xlsx_of_sheets(&report, None).unwrap();
    assert!(crate::crypt::is_encrypted(&std::fs::read(&report).unwrap()));
}

/// What a process leaves behind when it is killed. The other process is this
/// test binary, running `child_that_is_killed` with its own temp folder.
#[test]
fn a_killed_process_leaves_no_readable_data() {
    let run = |mode: &str| {
        let dir = WorkDir::new().unwrap();
        let (temp, ready) = (dir.path().join("temp"), dir.path().join("ready"));
        std::fs::create_dir(&temp).unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "duck_secure::tests::child_that_is_killed", "--ignored"])
            .env("CELLX_TEST_CHILD", mode)
            .env("CELLX_MEMORY_LIMIT", "60MB")
            .envs(["TMPDIR", "TMP", "TEMP"].map(|name| (name, &temp)))
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        for _ in 0..1200 {
            if ready.exists() || child.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(ready.exists(), "the process did not get to the point of being killed");
        child.kill().unwrap();
        child.wait().unwrap();
        let names: Vec<String> = files_under(&temp).iter().map(|p| p.strip_prefix(&temp).unwrap().display().to_string()).collect();
        for part in ["data.duckdb", "data.duckdb.wal", "duckdb_temp", "text.sealed", "saved.cellx"] {
            assert!(names.iter().any(|n| n.contains(part)), "no {part} in {names:?}");
        }
        leaks(&temp)
    };
    // The same without a password shows that the search finds what is there.
    let plain = run("plain");
    for part in ["data.duckdb", "data.duckdb.wal", "duckdb_temp"] {
        assert!(plain.iter().any(|n| n.ends_with(part) || (part == "duckdb_temp" && n.contains(part))), "{part}: {plain:?}");
    }
    assert_eq!(run("protected"), Vec::<String>::new());
}

#[test]
#[ignore = "run by a_killed_process_leaves_no_readable_data"]
fn child_that_is_killed() {
    let Ok(mode) = std::env::var("CELLX_TEST_CHILD") else { return };
    let temp = std::env::temp_dir();
    let mut wb = Workbook::new().unwrap();
    if mode == "protected" {
        wb.set_password(Some(Password::new("암호"))).unwrap();
    }
    // Strings are stored as they are, so that the search would find them.
    let as_is = "SET force_compression = 'uncompressed'; SET wal_autocheckpoint = '1GB';";
    wb.data().execute_internal(as_is).unwrap();
    wb.data().create_table_from_sql("고객", &secret_sql(20_000)).unwrap();
    project::save_project(&mut wb, &temp.join("saved.cellx")).unwrap();
    // Saving moved the data to its file: set again, and left in the WAL.
    wb.data().execute_internal(as_is).unwrap();
    wb.data().execute_internal("CREATE OR REPLACE TABLE 고객 AS SELECT * FROM 고객; CHECKPOINT;").unwrap();
    wb.data().execute_internal(&format!("INSERT INTO 고객 BY NAME SELECT 0 AS _rid, * FROM ({})", secret_sql(1000))).unwrap();
    // More than the memory limit.
    wb.data().execute_internal(&format!("CREATE TEMP TABLE big AS {}", secret_sql(1_500_000))).unwrap();
    let _text = crate::sealed::TempText::write::<CellxError>("csv", |out| Ok(writeln_mark(out)?)).unwrap();
    std::fs::write(temp.parent().unwrap().join("ready"), "").unwrap();
    std::thread::sleep(std::time::Duration::from_secs(300));
}

fn writeln_mark(out: &mut dyn std::io::Write) -> std::io::Result<()> {
    writeln!(out, "name\n{MARK}")
}

/// `CELLX_ROWS=5000000 cargo test --release … measure_protection -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn measure_protection() {
    let rows: u32 = std::env::var("CELLX_ROWS").ok().and_then(|v| v.parse().ok()).unwrap_or(3_000_000);
    let peak = || {
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let line = status.lines().find(|l| l.starts_with("VmHWM")).unwrap_or_default().to_string();
        line.split_whitespace().nth(1).and_then(|n| n.parse::<u64>().ok()).unwrap_or(0) / 1024
    };
    for protected in [false, true] {
        let dir = WorkDir::new().unwrap();
        let path = dir.path().join("m.cellx");
        let mut last = std::time::Instant::now();
        let mut step = |what: &str| {
            println!("{} {what}: {:.2} s (peak {} MB)", if protected { "protected" } else { "plain    " }, last.elapsed().as_secs_f64(), peak());
            last = std::time::Instant::now();
        };
        let mut wb = Workbook::new().unwrap();
        if protected {
            wb.set_password(Some(Password::new("암호"))).unwrap();
        }
        wb.data().create_table_from_sql("t", &format!("SELECT i AS id, md5(i::VARCHAR) AS name, (i * 7919) % 100003 AS k, i * 1.5 AS amount FROM range({rows}) t(i)")).unwrap();
        step("create (memory)");
        project::save_project(&mut wb, &path).unwrap();
        step("first save");
        wb.data().execute_internal("UPDATE t SET amount = 0 WHERE id = 5").unwrap();
        project::save_project(&mut wb, &path).unwrap();
        step("save after an edit");
        project::save_project(&mut wb, &path).unwrap();
        step("save again");
        drop(wb);
        step("close");
        let (wb, _) = project::open_project_with_password(&path, protected.then_some("암호")).unwrap();
        step("open");
        let query = |sql: &str| wb.data_store().execute_internal(sql).unwrap();
        query("CREATE TEMP TABLE a AS SELECT k, sum(amount), max(name) FROM t GROUP BY k");
        step("first aggregate, from disk");
        query("CREATE TEMP TABLE b AS SELECT k, sum(amount), max(name) FROM t GROUP BY k");
        step("second aggregate, in memory");
        query("CREATE TEMP TABLE c AS SELECT _rid FROM t ORDER BY name");
        step("sort");
        println!("size {} MB", std::fs::metadata(&path).unwrap().len() >> 20);
    }
}
