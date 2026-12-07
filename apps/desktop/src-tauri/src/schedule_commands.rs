//! In-app schedules (docs/design/auto-report.md 5.1): turning a report's
//! schedule on for this computer, the 30-second timer, running due reports
//! (the open project inside the app, other projects as a `run` child
//! process) and OS notices of failures.
use std::collections::HashSet;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use cellx_core::report::ReportSpec;
use cellx_run::history;
use cellx_run::runner::{IfOpen, RunOptions, RunRecord, RunStatus, Trigger};
use cellx_run::schedule::{self, DueRun, Paused, ScheduleEntry, ScheduleStore};
use chrono::{Local, TimeZone};
use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_notification::NotificationExt;

use crate::commands::{active_locale, is_project, lock, AppState};

type CmdResult<T> = Result<T, String>;

#[derive(Default)]
pub struct SchedulerState(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    /// The schedules lock: held while this app runs the schedules.
    lock: Option<File>,
    /// Reports being run now (project path, report id).
    running: HashSet<(String, String)>,
}

fn key(project: &str, report_id: &str) -> (String, String) {
    (project.to_string(), report_id.to_string())
}

fn data_dir() -> CmdResult<PathBuf> {
    history::default_data_dir().ok_or_else(|| "앱 데이터 폴더를 찾지 못했습니다".to_string())
}

/// A report's schedule as the dialog shows it.
#[derive(Serialize)]
pub struct ScheduleStatus {
    pub report_id: String,
    /// Turned on on this computer.
    pub enabled: bool,
    /// Why it does not run (credentials, changed definition).
    pub paused: Option<Paused>,
    /// The next time it runs (RFC 3339, local), when it runs.
    pub next_run: Option<String>,
    pub auth_failures: u32,
    /// Another CellX window runs the schedules (this one waits).
    pub other_app: bool,
}

fn statuses(state: &SchedulerState, project: &Path, reports: &[ReportSpec], store: &ScheduleStore) -> Vec<ScheduleStatus> {
    let other_app = state.0.lock().lock.is_none();
    let now = Local::now();
    reports
        .iter()
        .map(|r| {
            let entry = store.find(project, &r.id);
            let paused = entry.and_then(|e| e.paused.clone().or_else(|| e.check(reports).err()));
            let next_run = match (entry, &paused) {
                (Some(e), None) => schedule::next_after(&e.schedule, &now).map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, false)),
                _ => None,
            };
            ScheduleStatus {
                report_id: r.id.clone(),
                enabled: entry.is_some(),
                paused,
                next_run,
                auth_failures: entry.map(|e| e.auth_failures).unwrap_or(0),
                other_app,
            }
        })
        .collect()
}

fn open_project(state: &State<'_, AppState>) -> CmdResult<(PathBuf, Vec<ReportSpec>)> {
    let book = lock(state)?;
    let path = book.path.clone().filter(|p| is_project(p)).ok_or("프로젝트(.cellx)로 저장한 뒤 예약을 켤 수 있습니다")?;
    Ok((path, book.reports.clone()))
}

/// The schedules of the open project's reports on this computer.
#[tauri::command]
pub async fn report_schedules(state: State<'_, AppState>, sched: State<'_, SchedulerState>) -> CmdResult<Vec<ScheduleStatus>> {
    let book = lock(&state)?;
    let Some(path) = book.path.clone().filter(|p| is_project(p)) else { return Ok(Vec::new()) };
    let reports = book.reports.clone();
    drop(book);
    let store = ScheduleStore::load(&data_dir()?);
    Ok(statuses(&sched, &path, &reports, &store))
}

/// Turns the report's schedule on on this computer, for its definition as
/// it is now (also after a pause or a change elsewhere).
#[tauri::command]
pub async fn enable_report_schedule(state: State<'_, AppState>, sched: State<'_, SchedulerState>, report_id: String) -> CmdResult<Vec<ScheduleStatus>> {
    let (path, reports) = open_project(&state)?;
    let spec = reports.iter().find(|r| r.id == report_id).ok_or("보고서를 찾지 못했습니다")?;
    let dir = data_dir()?;
    let _guard = sched.0.lock();
    let mut store = ScheduleStore::load(&dir);
    store.enable(&path, spec, Local::now().timestamp_millis())?;
    store.save(&dir).map_err(|e| e.to_string())?;
    drop(_guard);
    Ok(statuses(&sched, &path, &reports, &store))
}

#[tauri::command]
pub async fn disable_report_schedule(state: State<'_, AppState>, sched: State<'_, SchedulerState>, report_id: String) -> CmdResult<Vec<ScheduleStatus>> {
    let (path, reports) = open_project(&state)?;
    let dir = data_dir()?;
    let _guard = sched.0.lock();
    let mut store = ScheduleStore::load(&dir);
    if store.disable(&path, &report_id) {
        store.save(&dir).map_err(|e| e.to_string())?;
    }
    drop(_guard);
    Ok(statuses(&sched, &path, &reports, &store))
}

/// Called when the dialog replaces the definitions: schedules turned on for
/// the old ones follow the edit.
pub fn follow_edit(app: &AppHandle, project: Option<&Path>, before: &[ReportSpec], after: &[ReportSpec]) {
    let (Some(project), Ok(dir)) = (project, data_dir()) else { return };
    let sched = app.state::<SchedulerState>();
    let _guard = sched.0.lock();
    let mut store = ScheduleStore::load(&dir);
    if store.follow_edit(project, before, after) {
        let _ = store.save(&dir);
    }
}

/// Starts the timer. The first check comes shortly after start (missed
/// times are written down then), the rest every 30 seconds.
pub fn start(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(5));
        loop {
            tick(&app);
            std::thread::sleep(schedule::TICK);
        }
    });
}

fn tick(app: &AppHandle) {
    let Ok(dir) = data_dir() else { return };
    let sched = app.state::<SchedulerState>();
    let runs = {
        let mut inner = sched.0.lock();
        if inner.lock.is_none() {
            // Another CellX window may have it; try again next time.
            inner.lock = schedule::claim(&dir).ok().flatten();
            if inner.lock.is_none() {
                return;
            }
        }
        let mut store = ScheduleStore::load(&dir);
        let running = &inner.running;
        let tick = store.collect(&Local::now(), |e| running.contains(&key(&e.project, &e.report_id)));
        for r in &tick.records {
            let _ = history::append(&dir, r);
        }
        if tick.changed {
            let _ = store.save(&dir);
        }
        let mut runs = Vec::new();
        for due in tick.runs {
            if let Some(entry) = store.find(&due.project, &due.report_id).cloned() {
                inner.running.insert(key(&entry.project, &entry.report_id));
                runs.push((due, entry));
            }
        }
        runs
    };
    for (due, entry) in runs {
        let app = app.clone();
        let dir = dir.clone();
        std::thread::spawn(move || {
            run_due(&app, &dir, &due, &entry);
            app.state::<SchedulerState>().0.lock().running.remove(&key(&entry.project, &entry.report_id));
        });
    }
}

/// Runs one due report and deals with the result.
fn run_due(app: &AppHandle, dir: &Path, due: &DueRun, entry: &ScheduleEntry) {
    let state = app.state::<AppState>();
    let open = lock(&state).map(|b| b.path.as_deref().is_some_and(|p| schedule::same_project(p, &due.project))).unwrap_or(false);
    let result = if open { run_in_app(app, due, entry) } else { run_child(dir, due, entry) };
    match result {
        Err(why) => {
            // Not run: the definition changed or is gone.
            let at = Local.timestamp_millis_opt(due.at_ms).single().unwrap_or_else(Local::now);
            let _ = history::append(dir, &schedule::paused_record(entry, &at, &why));
            set_paused(app, dir, due, why.clone());
            notify(app, &entry.report_name, Notice::Paused(&why));
        }
        Ok(record) => {
            let paused_now = {
                let sched = app.state::<SchedulerState>();
                let _guard = sched.0.lock();
                let mut store = ScheduleStore::load(dir);
                let paused = store.find_mut(&due.project, &due.report_id).map(|e| e.after_run(record.exit_code, record.error.as_deref())).unwrap_or(false);
                let _ = store.save(dir);
                paused
            };
            if paused_now {
                notify(app, &entry.report_name, Notice::Paused(&Paused::Credentials { message: record.error.clone().unwrap_or_default() }));
            } else if schedule::worth_notice(&record) {
                notify(app, &entry.report_name, Notice::Failed(&record));
            }
        }
    }
}

fn set_paused(app: &AppHandle, dir: &Path, due: &DueRun, why: Paused) {
    let sched = app.state::<SchedulerState>();
    let _guard = sched.0.lock();
    let mut store = ScheduleStore::load(dir);
    if let Some(e) = store.find_mut(&due.project, &due.report_id) {
        e.paused = Some(why);
        let _ = store.save(dir);
    }
}

/// The open project: on the workbook as it is now, like 'run now'. The
/// project is not saved; the screen is told to refresh.
fn run_in_app(app: &AppHandle, due: &DueRun, entry: &ScheduleEntry) -> Result<RunRecord, Paused> {
    let state = app.state::<AppState>();
    let mut book = lock(&state).map_err(|_| Paused::Removed)?;
    entry.check(&book.reports)?;
    let mut options = RunOptions::new();
    options.report = Some(due.report_id.clone());
    options.trigger = Trigger::AppSchedule;
    options.if_open = IfOpen::ReadOnly;
    options.save = Some(false);
    options.cancel = Arc::new(AtomicBool::new(false));
    let mut assets = book.assets();
    let record = cellx_run::runner::run_open(&mut book.wb, &mut assets, &due.project, &options);
    book.pipelines = assets.pipelines;
    book.connectors = assets.connectors;
    book.transform_runs = assets.transform_runs;
    book.dirty = true;
    book.edits += 1;
    drop(book);
    let _ = app.emit("report-scheduled-run", record.clone());
    Ok(record)
}

/// Another project: the app's own executable with `run` (it locks the
/// project, saves it as the report says, and writes the history itself).
fn run_child(dir: &Path, due: &DueRun, entry: &ScheduleEntry) -> Result<RunRecord, Paused> {
    let reports = match cellx_core::project::read_reports(&due.project) {
        Ok(r) => r,
        Err(e) => {
            // The project is gone or unreadable: a failed run, not a pause
            // (it may be on a drive that comes back).
            let mut r = schedule::child_failed_record(entry, None, "");
            r.exit_code = cellx_run::runner::exit::INVALID;
            r.error = Some(format!("프로젝트 파일을 읽지 못했습니다: {e}"));
            let _ = history::append(dir, &r);
            return Ok(r);
        }
    };
    entry.check(&reports)?;
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            let r = schedule::child_failed_record(entry, None, &e.to_string());
            let _ = history::append(dir, &r);
            return Ok(r);
        }
    };
    let output = schedule::child_command(&exe, &due.project, &due.report_id).output();
    let record = match output {
        Ok(out) => match schedule::parse_child_output(&String::from_utf8_lossy(&out.stdout)) {
            Some(r) => r,
            None => {
                let r = schedule::child_failed_record(entry, out.status.code(), &String::from_utf8_lossy(&out.stderr));
                let _ = history::append(dir, &r);
                r
            }
        },
        Err(e) => {
            let r = schedule::child_failed_record(entry, None, &e.to_string());
            let _ = history::append(dir, &r);
            r
        }
    };
    Ok(record)
}

enum Notice<'a> {
    Failed(&'a RunRecord),
    Paused(&'a Paused),
}

/// The OS notice's title and text in the app's language.
fn notice_text(locale: &str, report: &str, notice: &Notice) -> (String, String) {
    let lang = &locale[..2.min(locale.len())];
    let zh_tw = locale == "zh-TW";
    match notice {
        Notice::Failed(r) => {
            let title = match (lang, zh_tw) {
                ("ko", _) => format!("자동 보고서 실패: {report}"),
                ("ja", _) => format!("自動レポート失敗: {report}"),
                ("zh", true) => format!("自動報表失敗: {report}"),
                ("zh", false) => format!("自动报表失败: {report}"),
                _ => format!("Automatic report failed: {report}"),
            };
            let partial = r.status == RunStatus::Partial;
            let body = r.error.clone().filter(|e| !e.is_empty()).unwrap_or_else(|| {
                match (lang, zh_tw, partial) {
                    ("ko", _, true) => "일부 출력만 썼습니다",
                    ("ko", _, false) => "실행이 실패했습니다",
                    ("ja", _, true) => "一部の出力のみ書き込みました",
                    ("ja", _, false) => "実行に失敗しました",
                    ("zh", true, true) => "僅寫入了部分輸出",
                    ("zh", true, false) => "執行失敗",
                    ("zh", false, true) => "仅写入了部分输出",
                    ("zh", false, false) => "运行失败",
                    (_, _, true) => "Only some outputs were written",
                    _ => "The run failed",
                }
                .to_string()
            });
            (title, body)
        }
        Notice::Paused(why) => {
            let title = match (lang, zh_tw) {
                ("ko", _) => format!("자동 보고서 예약을 멈췄습니다: {report}"),
                ("ja", _) => format!("自動レポートのスケジュールを停止しました: {report}"),
                ("zh", true) => format!("已停止自動報表排程: {report}"),
                ("zh", false) => format!("已停止自动报表计划: {report}"),
                _ => format!("Automatic report schedule stopped: {report}"),
            };
            let body = match (why, lang, zh_tw) {
                (Paused::Credentials { .. }, "ko", _) => "로그인이 연속 2번 실패했습니다. 자격 증명을 확인한 뒤 자동 보고서에서 예약을 다시 켜세요",
                (Paused::Credentials { .. }, "ja", _) => "サインインが 2 回続けて失敗しました。資格情報を確認してから、自動レポートでスケジュールを再度オンにしてください",
                (Paused::Credentials { .. }, "zh", true) => "連續 2 次登入失敗。請檢查憑證後在自動報表中重新開啟排程",
                (Paused::Credentials { .. }, "zh", false) => "连续 2 次登录失败。请检查凭据后在自动报表中重新开启计划",
                (Paused::Credentials { .. }, _, _) => "Sign-in failed twice in a row. Check the credentials, then turn the schedule on again in Automatic reports",
                (Paused::Changed, "ko", _) => "이 PC에서 예약을 켠 뒤 보고서 정의가 바뀌었습니다. 자동 보고서에서 확인하고 다시 켜세요",
                (Paused::Changed, "ja", _) => "スケジュールをオンにした後でレポート定義が変更されました。自動レポートで確認して再度オンにしてください",
                (Paused::Changed, "zh", true) => "開啟排程後報表定義已變更。請在自動報表中確認並重新開啟",
                (Paused::Changed, "zh", false) => "开启计划后报表定义已更改。请在自动报表中确认并重新开启",
                (Paused::Changed, _, _) => "The report definition changed after the schedule was turned on. Check it in Automatic reports and turn it on again",
                (Paused::Removed, "ko", _) => "프로젝트에 이 보고서나 예약이 없습니다",
                (Paused::Removed, "ja", _) => "プロジェクトにこのレポートまたはスケジュールがありません",
                (Paused::Removed, "zh", true) => "專案中沒有此報表或排程",
                (Paused::Removed, "zh", false) => "项目中没有此报表或计划",
                (Paused::Removed, _, _) => "The project no longer has this report or its schedule",
            };
            (title, body.to_string())
        }
    }
}

fn notify(app: &AppHandle, report: &str, notice: Notice) {
    let (title, body) = notice_text(&active_locale(), report, &notice);
    let _ = app.notification().builder().title(title).body(body).show();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_follow_the_app_language() {
        let mut r = RunRecord::new(Path::new("p.cellx"), "app-schedule", false);
        r.status = RunStatus::Failed;
        let (title, body) = notice_text("ko-KR", "매출", &Notice::Failed(&r));
        assert_eq!((title.as_str(), body.as_str()), ("자동 보고서 실패: 매출", "실행이 실패했습니다"));
        r.error = Some("HTTP 500".into());
        assert_eq!(notice_text("en-US", "Sales", &Notice::Failed(&r)).1, "HTTP 500");
        assert!(notice_text("zh-TW", "x", &Notice::Paused(&Paused::Changed)).0.contains("排程"));
        assert!(notice_text("zh-CN", "x", &Notice::Paused(&Paused::Changed)).0.contains("计划"));
        assert!(notice_text("ja-JP", "x", &Notice::Paused(&Paused::Removed)).1.contains("プロジェクト"));
    }
}
