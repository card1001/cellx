//! `cellx run` as a process: exit codes, text and JSON output, the log file.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use cellx_core::project::{self, ProjectAssets};
use cellx_core::report::ReportSpec;
use cellx_core::Workbook;

fn project(reports: Vec<ReportSpec>) -> PathBuf {
    let dir = project::new_work_dir().unwrap().join("proj");
    std::fs::create_dir_all(&dir).unwrap();
    let mut wb = Workbook::new().unwrap();
    wb.set_input(0, 1, 1, "합계").unwrap();
    wb.set_input(0, 1, 2, "=1+2").unwrap();
    let path = dir.join("매출.cellx");
    let assets = ProjectAssets {
        reports,
        ..Default::default()
    };
    project::save_project_assets(&mut wb, &path, &assets).unwrap();
    path
}

fn report() -> ReportSpec {
    serde_json::from_value(serde_json::json!({
        "id": "daily", "name": "매일",
        "outputs": [{"kind": "sheet_csv", "sheet": "Sheet1", "path": "out/sheet.csv"}],
    }))
    .unwrap()
}

fn cellx(args: &[&str], data_dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cellx"))
        .arg("run")
        .args(args)
        .env("CELLX_DATA_DIR", data_dir)
        .output()
        .unwrap()
}

#[test]
fn a_run_writes_outputs_and_exits_zero() {
    let p = project(vec![report()]);
    let data = p.parent().unwrap().join("appdata");
    let out = cellx(&[p.to_str().unwrap()], &data);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("종료 코드 0") && text.contains("sheet.csv"),
        "{text}"
    );
    let csv = std::fs::read_to_string(p.parent().unwrap().join("out/sheet.csv")).unwrap();
    assert!(csv.contains("합계") && csv.contains('3'), "{csv}");
}

#[test]
fn json_output_and_log_file() {
    let p = project(vec![report()]);
    let data = p.parent().unwrap().join("appdata");
    let log = p.parent().unwrap().join("run.log");
    let out = cellx(
        &[
            p.to_str().unwrap(),
            "--json",
            "--no-save",
            "--log",
            log.to_str().unwrap(),
        ],
        &data,
    );
    assert_eq!(out.status.code(), Some(0));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["report_id"], "daily");
    assert_eq!(v["exit_code"], 0);
    assert_eq!(v["project_saved"], false);
    let logged = std::fs::read_to_string(&log).unwrap();
    assert!(logged.contains("\"exit_code\": 0"), "{logged}");
}

#[test]
fn dry_run_writes_nothing() {
    let p = project(vec![report()]);
    let data = p.parent().unwrap().join("appdata");
    let out = cellx(&[p.to_str().unwrap(), "--dry-run", "--json"], &data);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(!p.parent().unwrap().join("out/sheet.csv").exists());
    assert!(!data.exists(), "a dry run keeps no history");
}

#[test]
fn bad_arguments_and_projects_exit_two() {
    let data = project::new_work_dir().unwrap();
    assert_eq!(cellx(&[], &data).status.code(), Some(2));
    assert_eq!(cellx(&["없는파일.cellx"], &data).status.code(), Some(2));
    let p = project(vec![report()]);
    assert_eq!(
        cellx(&[p.to_str().unwrap(), "--report", "nope"], &data)
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        cellx(&[p.to_str().unwrap(), "--bogus"], &data)
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn a_project_the_app_has_open_is_skipped_on_request() {
    let p = project(vec![report()]);
    let data = p.parent().unwrap().join("appdata");
    let _app = cellx_run::lock::hold_for_app(&p).unwrap().unwrap();
    assert_eq!(
        cellx(&[p.to_str().unwrap(), "--if-open", "skip"], &data)
            .status
            .code(),
        Some(3)
    );
    // The default still runs, from the saved file, without saving the project.
    let out = cellx(&[p.to_str().unwrap(), "--json"], &data);
    assert_eq!(out.status.code(), Some(0));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["project_saved"], false);
}
