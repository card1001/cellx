//! Whole runs of a report over a project on disk: a local file connection
//! and a REST API on 127.0.0.1, cleaning, outputs, saving, locks, failures.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use cellx_core::project::{self, ProjectAssets, SavedConnector, SavedPipeline};
use cellx_core::report::ReportSpec;
use cellx_core::Workbook;
use cellx_run::runner::{exit, IfOpen, StepStatus};
use cellx_run::{history, lock, refresh, Credentials, RunOptions, RunStatus};

struct Fixture {
    dir: PathBuf,
    project: PathBuf,
    source: PathBuf,
    data_dir: PathBuf,
}

fn connector(path: &Path) -> SavedConnector {
    serde_json::from_value(serde_json::json!({
        "id": "orders", "name": "주문", "path": path.to_str().unwrap(), "table_name": "orders",
        "locale": "en-US", "source_type": "local_file",
    }))
    .unwrap()
}

fn pipeline() -> SavedPipeline {
    serde_json::from_value(serde_json::json!({
        "id": "clean", "name": "주문 정리",
        "pipeline": {"source_table": "orders", "steps": [{"type": "select_columns", "columns": ["id", "amount"]}]},
    }))
    .unwrap()
}

fn report(json: serde_json::Value) -> ReportSpec {
    serde_json::from_value(json).unwrap()
}

/// A project with one local CSV connection (`orders`, imported), the
/// pipeline `clean`, a formula on the first sheet, and `reports`.
fn fixture(reports: Vec<ReportSpec>) -> Fixture {
    let dir = cellx_core::project::new_work_dir().unwrap().join("proj");
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("orders.csv");
    std::fs::write(&source, "id,amount,note\n1,10,a\n2,20,b\n").unwrap();
    let mut wb = Workbook::new().unwrap();
    let mut c = connector(&source);
    let fp = refresh::file_fingerprint(&source).unwrap();
    refresh::refresh_file(&mut wb, &mut c, fp, true).unwrap();
    wb.set_input(0, 1, 1, "합계").unwrap();
    wb.set_input(0, 1, 2, "=1+2").unwrap();
    let project = dir.join("매출.cellx");
    let assets = ProjectAssets { pipelines: vec![pipeline()], connectors: vec![c], transform_runs: Vec::new(), reports, power_query: None };
    project::save_project_assets(&mut wb, &project, &assets).unwrap();
    let data_dir = dir.join("appdata");
    Fixture { dir, project, source, data_dir }
}

fn options(f: &Fixture) -> RunOptions {
    let mut o = RunOptions::new();
    o.credentials = Credentials::env_only(|_| None);
    o.data_dir = Some(f.data_dir.clone());
    o.replace_retry = Duration::from_millis(1);
    o
}

fn daily() -> ReportSpec {
    report(serde_json::json!({
        "id": "daily", "name": "매일",
        "pipelines": [{"pipeline_id": "clean", "output_table": "orders_clean", "incremental": true}],
        "outputs": [
            {"kind": "workbook", "path": "out/{project}_{date}.xlsx"},
            {"kind": "data_sheet", "table": "orders_clean", "path": "out/clean.csv", "format": "csv"},
            {"kind": "sheet_csv", "sheet": "Sheet1", "path": "out/sheet.csv"},
        ],
    }))
}

/// Files whose name marks them as temporary, anywhere under `dir`.
fn leftovers(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(leftovers(&p));
        } else if p.file_name().unwrap().to_string_lossy().contains("cellx-run-") || p.to_string_lossy().ends_with("-tmp") {
            out.push(p);
        }
    }
    out
}

#[test]
fn unstable_bridge_stops_before_outputs_and_project_save() {
    let f = fixture(vec![daily()]);
    let (mut wb, assets) = project::open_project_assets(&f.project).unwrap();
    // orders has ids 1 and 2. C1 alternates between 0 and 1 via D1.
    wb.set_input(0, 1, 4, "=1-C1").unwrap();
    wb.set_input(0, 1, 3, "=COUNTIFS(orders[id],D1)").unwrap();
    assert!(wb.recalc().unwrap().not_converged);
    project::save_project_assets(&mut wb, &f.project, &assets).unwrap();
    drop(wb);
    let before = std::fs::read(&f.project).unwrap();
    let out = f.dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("clean.csv"), "original").unwrap();
    let r = cellx_run::run(&f.project, &options(&f));
    assert_eq!((r.status, r.exit_code), (RunStatus::Failed, exit::STEP_FAILED), "{r:#?}");
    let last = r.steps.last().unwrap();
    assert_eq!(last.kind, "recalc");
    assert_eq!(last.status, StepStatus::Failed);
    assert!(r.outputs.is_empty() && !r.project_saved);
    assert_eq!(std::fs::read(f.project).unwrap(), before);
    assert_eq!(std::fs::read_to_string(out.join("clean.csv")).unwrap(), "original");
    assert_eq!(std::fs::read_dir(out).unwrap().count(), 1);
}

#[test]
fn a_whole_run_writes_every_output_and_saves_the_project() {
    let f = fixture(vec![daily()]);
    std::fs::write(&f.source, "id,amount,note\n1,10,a\n2,20,b\n3,30,c\n").unwrap();
    let r = cellx_run::run(&f.project, &options(&f));
    assert_eq!((r.status, r.exit_code), (RunStatus::Succeeded, exit::OK), "{r:#?}");
    assert!(r.project_saved);
    let kinds: Vec<&str> = r.steps.iter().map(|s| s.kind.as_str()).collect();
    assert_eq!(kinds, ["refresh", "pipeline", "recalc", "output", "output", "output", "save"]);
    assert_eq!(r.steps[0].rows, Some(3));
    assert_eq!(r.steps[1].rows, Some(3));

    let out = f.dir.join("out");
    let clean = std::fs::read_to_string(out.join("clean.csv")).unwrap();
    assert_eq!(clean.trim_start_matches('\u{feff}').replace("\r\n", "\n"), "id,amount\n1,10\n2,20\n3,30\n");
    let sheet = std::fs::read_to_string(out.join("sheet.csv")).unwrap();
    assert!(sheet.contains("합계,3"), "{sheet}");
    let date = &r.started_at[..10];
    let xlsx = out.join(format!("매출_{date}.xlsx"));
    assert!(Workbook::open_xlsx(&xlsx).is_ok());
    assert!(r.outputs.iter().all(|o| o.written && o.bytes.unwrap_or(0) > 0), "{:?}", r.outputs);
    assert!(leftovers(&f.dir).is_empty(), "{:?}", leftovers(&f.dir));
    assert!(!lock::owner_path(&f.project).exists());

    // The project now has the new data, the connection's new fingerprint
    // and the pipeline's checkpoint, so the next run is incremental.
    let (mut wb, assets) = project::open_project_assets(&f.project).unwrap();
    assert_eq!(wb.data().table_info("orders_clean").unwrap().rows, 3);
    assert_eq!(assets.connectors[0].fingerprint, refresh::file_fingerprint(&f.source).unwrap());
    let p = &assets.pipelines[0];
    assert_eq!(p.incremental_output_table.as_deref(), Some("orders_clean"));
    assert!(p.last_incremental_source_rid.is_some() && p.incremental_source_signature.is_some());
    assert_eq!(assets.transform_runs.len(), 1);
    assert_eq!(assets.reports, vec![daily()], "the report definition is kept");

    let runs = history::read(&f.data_dir, &f.project, "daily", 10);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].run_id, r.run_id);
}

#[test]
fn run_open_uses_the_open_workbook_without_saving_and_reports_steps() {
    let f = fixture(vec![daily()]);
    std::fs::write(&f.source, "id,amount,note\n1,10,a\n2,20,b\n3,30,c\n").unwrap();
    let before = std::fs::read(&f.project).unwrap();
    let (mut wb, mut assets) = project::open_project_assets(&f.project).unwrap();
    // An edit that is not saved: the run must use it.
    wb.set_input(0, 1, 2, "=10+20").unwrap();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let mut o = options(&f);
    o.on_step = cellx_run::runner::StepHook(Some({
        let seen = seen.clone();
        std::sync::Arc::new(move |s: &cellx_run::runner::StepRecord| seen.lock().unwrap().push(s.kind.clone()))
    }));
    let r = cellx_run::runner::run_open(&mut wb, &mut assets, &f.project, &o);
    assert_eq!((r.status, r.exit_code), (RunStatus::Succeeded, exit::OK), "{r:#?}");
    assert!(!r.project_saved);
    assert_eq!(std::fs::read(&f.project).unwrap(), before, "the project file is untouched");
    assert_eq!(*seen.lock().unwrap(), ["refresh", "pipeline", "recalc", "output", "output", "output"]);
    let sheet = std::fs::read_to_string(f.dir.join("out").join("sheet.csv")).unwrap();
    assert!(sheet.contains("합계,30"), "{sheet}");
    assert_eq!(wb.data().table_info("orders_clean").unwrap().rows, 3);
    assert!(assets.pipelines[0].last_incremental_source_rid.is_some(), "checkpoint kept in the open assets");
    assert!(leftovers(&f.dir).is_empty());
}

#[test]
fn a_failed_step_leaves_old_outputs_and_the_project_alone() {
    let mut spec = daily();
    spec.outputs = vec![
        serde_json::from_value(serde_json::json!({"kind": "data_sheet", "table": "orders_clean", "path": "clean.csv", "format": "csv"})).unwrap(),
        serde_json::from_value(serde_json::json!({"kind": "workbook", "path": "book.xlsx"})).unwrap(),
    ];
    let f = fixture(vec![spec.clone()]);
    std::fs::write(f.dir.join("clean.csv"), "OLD").unwrap();
    std::fs::write(f.dir.join("book.xlsx"), "OLD").unwrap();
    let before = std::fs::read(&f.project).unwrap();

    // The source's columns changed: never accepted without a person.
    std::fs::write(&f.source, "id,amount\n1,10\n").unwrap();
    let r = cellx_run::run(&f.project, &options(&f));
    assert_eq!((r.status, r.exit_code), (RunStatus::Failed, exit::STEP_FAILED), "{r:#?}");
    assert!(r.error.as_deref().unwrap().contains("SCHEMA_DRIFT"), "{:?}", r.error);
    assert_eq!(r.steps.last().unwrap().status, StepStatus::Failed);
    assert_eq!(std::fs::read_to_string(f.dir.join("clean.csv")).unwrap(), "OLD");
    assert_eq!(std::fs::read(&f.project).unwrap(), before);

    // 'Continue' goes on with the old data, as a warning.
    let mut lenient = spec.clone();
    lenient.on_refresh_error = cellx_core::report::OnError::Continue;
    lenient.save_project = false;
    let g = fixture(vec![lenient]);
    std::fs::write(&g.source, "id,amount\n1,10\n").unwrap();
    let r = cellx_run::run(&g.project, &options(&g));
    assert_eq!((r.status, r.exit_code), (RunStatus::Warning, exit::OK), "{r:#?}");
    assert!(std::fs::read_to_string(g.dir.join("clean.csv")).unwrap().contains("2,20"));

    // A later output that may not overwrite: the earlier one, already
    // written to its temporary file, is thrown away.
    let mut keep = spec;
    keep.outputs[1] = serde_json::from_value(serde_json::json!({"kind": "workbook", "path": "book.xlsx", "overwrite": "keep"})).unwrap();
    let h = fixture(vec![keep]);
    std::fs::write(h.dir.join("clean.csv"), "OLD").unwrap();
    std::fs::write(h.dir.join("book.xlsx"), "OLD").unwrap();
    let before = std::fs::read(&h.project).unwrap();
    let r = cellx_run::run(&h.project, &options(&h));
    assert_eq!(r.exit_code, exit::STEP_FAILED, "{r:#?}");
    assert!(r.error.as_deref().unwrap().contains("덮어쓰기 안 함"));
    assert_eq!(std::fs::read_to_string(h.dir.join("clean.csv")).unwrap(), "OLD");
    assert_eq!(std::fs::read_to_string(h.dir.join("book.xlsx")).unwrap(), "OLD");
    assert_eq!(std::fs::read(&h.project).unwrap(), before);
    assert!(leftovers(&h.dir).is_empty(), "{:?}", leftovers(&h.dir));
    assert_eq!(history::read(&h.data_dir, &h.project, "daily", 5)[0].status, RunStatus::Failed);
}

#[test]
fn numbered_outputs_and_failing_quality() {
    let spec = report(serde_json::json!({
        "id": "q", "name": "품질", "quality": "fail", "save_project": false,
        "outputs": [{"kind": "data_sheet", "table": "orders", "path": "o.csv", "format": "csv", "overwrite": "number"}],
    }));
    let f = fixture(vec![spec.clone()]);
    std::fs::write(f.dir.join("o.csv"), "OLD").unwrap();
    let r = cellx_run::run(&f.project, &options(&f));
    assert_eq!(r.exit_code, exit::OK, "{r:#?}");
    assert_eq!(std::fs::read_to_string(f.dir.join("o.csv")).unwrap(), "OLD");
    assert!(f.dir.join("o (2).csv").is_file());

    // A rule the data breaks, saved in the project.
    let (mut wb, assets) = project::open_project_assets(&f.project).unwrap();
    let rules = serde_json::from_value(serde_json::json!([{"type": "range", "column": "amount", "max": "15"}])).unwrap();
    wb.set_quality_rules("orders", rules);
    project::save_project_assets(&mut wb, &f.project, &assets).unwrap();
    drop(wb);
    let r = cellx_run::run(&f.project, &options(&f));
    assert_eq!(r.exit_code, exit::STEP_FAILED, "{r:#?}");
    let q = r.steps.iter().find(|s| s.kind == "quality").unwrap();
    assert_eq!((q.status, q.rows), (StepStatus::Failed, Some(1)));
    assert!(!f.dir.join("o (3).csv").exists());
}

#[test]
fn locks_decide_who_runs() {
    let f = fixture(vec![daily()]);
    let before = std::fs::read(&f.project).unwrap();

    let held = match lock::acquire(&f.project).unwrap() {
        lock::Acquired::Owner(l) => l,
        other => panic!("{other:?}"),
    };
    let r = cellx_run::run(&f.project, &options(&f));
    assert_eq!((r.status, r.exit_code), (RunStatus::Skipped, exit::BUSY), "{r:#?}");
    assert!(!f.dir.join("out").exists());
    drop(held);

    let app = lock::hold_for_app(&f.project).unwrap().unwrap();
    let mut skip = options(&f);
    skip.if_open = IfOpen::Skip;
    assert_eq!(cellx_run::run(&f.project, &skip).exit_code, exit::BUSY);
    // Read-only: the outputs, but not the project.
    let r = cellx_run::run(&f.project, &options(&f));
    assert_eq!((r.status, r.exit_code), (RunStatus::Warning, exit::OK), "{r:#?}");
    assert!(!r.project_saved && r.save_note.is_some());
    assert!(f.dir.join("out").join("clean.csv").is_file());
    assert_eq!(std::fs::read(&f.project).unwrap(), before);
    drop(app);

    let history = history::read(&f.data_dir, &f.project, "daily", 10);
    assert_eq!(history.iter().map(|r| r.status).collect::<Vec<_>>(), [RunStatus::Warning, RunStatus::Skipped, RunStatus::Skipped]);
}

#[test]
fn cancel_and_timeout_stop_with_code_5() {
    let f = fixture(vec![daily()]);
    let o = options(&f);
    o.cancel.store(true, Ordering::Release);
    let r = cellx_run::run(&f.project, &o);
    assert_eq!(r.exit_code, exit::TIMEOUT, "{r:#?}");
    assert!(r.error.as_deref().unwrap().contains("취소"));

    let mut o = options(&f);
    o.timeout = Duration::ZERO;
    let r = cellx_run::run(&f.project, &o);
    assert_eq!(r.exit_code, exit::TIMEOUT, "{r:#?}");
    assert!(r.error.as_deref().unwrap().contains("시간 제한"));
    assert!(!f.dir.join("out").exists());
}

#[test]
fn definition_problems_and_report_choice_are_code_2() {
    let f = fixture(vec![]);
    let r = cellx_run::run(&f.project, &options(&f));
    assert_eq!(r.exit_code, exit::INVALID);
    assert!(r.error.unwrap().contains("자동 보고서가 없습니다"));

    let bad = report(serde_json::json!({"id": "bad", "name": "잘못", "outputs": [{"kind": "workbook", "path": "매출.cellx"}]}));
    let g = fixture(vec![daily(), bad]);
    let r = cellx_run::run(&g.project, &options(&g));
    assert_eq!(r.exit_code, exit::INVALID);
    assert!(r.error.unwrap().contains("--report"));
    let mut o = options(&g);
    o.report = Some("잘못".into());
    let r = cellx_run::run(&g.project, &o);
    assert_eq!((r.exit_code, r.report_id.as_str()), (exit::INVALID, "bad"));
    assert!(r.problems.iter().any(|p| p.message.contains("프로젝트 파일")), "{:?}", r.problems);
    o.report = Some("nope".into());
    assert!(cellx_run::run(&g.project, &o).error.unwrap().contains("매일 (daily)"));
    assert_eq!(cellx_run::run(&g.dir.join("없음.cellx"), &options(&g)).exit_code, exit::INVALID);
}

#[test]
fn dry_run_checks_without_writing() {
    let f = fixture(vec![daily()]);
    let mut o = options(&f);
    o.dry_run = true;
    let before = std::fs::read(&f.project).unwrap();
    let r = cellx_run::run(&f.project, &o);
    assert_eq!(r.exit_code, exit::OK, "{r:#?}");
    assert!(r.steps.iter().all(|s| s.kind == "check" && s.status == StepStatus::Ok));
    assert_eq!(r.steps.len(), 4, "one connection, three outputs");
    assert!(!f.dir.join("out").exists());
    assert_eq!(std::fs::read(&f.project).unwrap(), before);
    assert!(history::read(&f.data_dir, &f.project, "daily", 1).is_empty(), "dry runs are not history");

    std::fs::remove_file(&f.source).unwrap();
    let r = cellx_run::run(&f.project, &o);
    assert_eq!(r.exit_code, exit::STEP_FAILED);
    assert!(r.error.unwrap().contains("원본 파일이 없습니다"));
}

/// Serves `body` as JSON to every request on 127.0.0.1, `count` times.
fn serve(body: &'static str, count: usize) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://127.0.0.1:{}/items", listener.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for _ in 0..count {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
            }
            let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        }
    });
    address
}

#[test]
fn rest_connection_with_an_environment_token() {
    let address = serve(r#"[{"id":1,"amount":5},{"id":2,"amount":7}]"#, 1);
    let origin = address.trim_end_matches("/items").to_string();
    let dir = cellx_core::project::new_work_dir().unwrap();
    let project = dir.join("api.cellx");
    let api: SavedConnector = serde_json::from_value(serde_json::json!({
        "id": "api", "name": "API", "path": address, "table_name": "api_rows", "locale": "en-US",
        "source_type": "rest_api", "credential_ref": "sales-api",
    }))
    .unwrap();
    let spec = report(serde_json::json!({
        "id": "api", "name": "API",
        "outputs": [{"kind": "data_sheet", "table": "api_rows", "path": "rows.csv", "format": "csv"}],
    }));
    let mut wb = Workbook::new().unwrap();
    let assets = ProjectAssets { connectors: vec![api], reports: vec![spec], ..ProjectAssets::default() };
    project::save_project_assets(&mut wb, &project, &assets).unwrap();

    let mut o = RunOptions::new();
    o.data_dir = None;
    let env_origin = origin.clone();
    o.credentials = Credentials::env_only(move |name| match name {
        "CELLX_SECRET_SALES_API" => Some("t0ken".into()),
        "CELLX_SECRET_SALES_API_ORIGIN" => Some(env_origin.clone()),
        _ => None,
    });
    o.dry_run = true;
    assert_eq!(cellx_run::run(&project, &o).exit_code, exit::OK);
    o.dry_run = false;
    let r = cellx_run::run(&project, &o);
    assert_eq!(r.exit_code, exit::OK, "{r:#?}");
    let rows = std::fs::read_to_string(dir.join("rows.csv")).unwrap();
    assert!(rows.contains("7,2"), "{rows}");

    // A token for another address: a credential failure, code 4, and
    // nothing is sent or written.
    std::fs::remove_file(dir.join("rows.csv")).unwrap();
    o.credentials = Credentials::env_only(|name| match name {
        "CELLX_SECRET_SALES_API" => Some("t0ken".into()),
        "CELLX_SECRET_SALES_API_ORIGIN" => Some("https://api.example.com".into()),
        _ => None,
    });
    let r = cellx_run::run(&project, &o);
    assert_eq!((r.status, r.exit_code), (RunStatus::Failed, exit::CREDENTIAL), "{r:#?}");
    assert!(r.error.unwrap().contains("환경 변수를 설정"));
    assert!(!dir.join("rows.csv").exists());
    o.dry_run = true;
    assert_eq!(cellx_run::run(&project, &o).exit_code, exit::CREDENTIAL);
}
