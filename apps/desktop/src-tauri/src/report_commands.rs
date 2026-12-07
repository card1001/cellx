//! Tauri commands for the automatic-report dialog: definitions, checks,
//! 'run now' (on the open workbook, unsaved changes included) and history.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use cellx_core::report::{expand_path, ReportSpec, SpecProblem, Webhook};
use cellx_run::credentials::{self, Credentials};
use cellx_run::os_task::{self, Os, TaskPlan, TaskSpec};
use cellx_run::webhook;
use cellx_run::runner::{IfOpen, RunOptions, RunRecord, StepHook, Trigger};
use parking_lot::Mutex;
use serde::Serialize;
use tauri::{Emitter, State};

use crate::commands::{is_project, lock, AppState, Book};

type CmdResult<T> = Result<T, String>;

/// The cancel flag of the run in progress, if any.
#[derive(Default)]
pub struct ReportRunState(Mutex<Option<Arc<AtomicBool>>>);

#[derive(Serialize)]
pub struct ReportsInfo {
    pub reports: Vec<ReportSpec>,
    /// Per report, in the same order: what keeps it from running.
    pub problems: Vec<Vec<SpecProblem>>,
    /// The project is saved to a `.cellx` file (a run needs one).
    pub has_project: bool,
    /// Unsaved changes: a run uses the saved file.
    pub dirty: bool,
}

fn collect(book: &mut Book) -> ReportsInfo {
    let path = book.path.clone().filter(|p| is_project(p));
    let reports = book.reports.clone();
    let pipelines = book.pipelines.clone();
    let connectors = book.connectors.clone();
    let problems = reports.iter().map(|r| r.validate(&mut book.wb, &pipelines, &connectors, path.as_deref())).collect();
    ReportsInfo { reports, problems, has_project: path.is_some(), dirty: book.dirty }
}

#[tauri::command]
pub async fn list_reports(state: State<'_, AppState>) -> CmdResult<ReportsInfo> {
    let mut book = lock(&state)?;
    Ok(collect(&mut book))
}

/// Replaces all definitions (the dialog edits the whole list).
#[tauri::command]
pub async fn save_reports(app: tauri::AppHandle, state: State<'_, AppState>, reports: Vec<ReportSpec>) -> CmdResult<ReportsInfo> {
    let dup = cellx_core::report::duplicate_ids(&reports);
    if !dup.is_empty() {
        return Err(format!("같은 id의 보고서가 있습니다: {}", dup.join(", ")));
    }
    let mut book = lock(&state)?;
    if book.reports != reports {
        // Schedules turned on on this computer follow an edit made here.
        let project = book.path.clone().filter(|p| is_project(p));
        crate::schedule_commands::follow_edit(&app, project.as_deref(), &book.reports, &reports);
        book.reports = reports;
        book.dirty = true;
        book.edits += 1;
    }
    Ok(collect(&mut book))
}

/// The path an output would be written to now (the dialog's preview).
#[tauri::command]
pub async fn preview_report_path(state: State<'_, AppState>, template: String, report: String) -> CmdResult<String> {
    let book = lock(&state)?;
    let project = book.path.clone();
    let base = project.as_deref().and_then(|p| p.parent()).map(|p| p.to_path_buf()).unwrap_or_default();
    let name = project.as_deref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let stamp = cellx_run::runner::stamp_now();
    expand_path(&template, &stamp, &report, &name, &base).map(|p| p.display().to_string())
}

#[tauri::command]
pub async fn report_history(state: State<'_, AppState>, report_id: String, limit: Option<usize>) -> CmdResult<Vec<RunRecord>> {
    let project = lock(&state)?.path.clone().ok_or("저장한 프로젝트가 아닙니다")?;
    let Some(dir) = cellx_run::history::default_data_dir() else { return Ok(Vec::new()) };
    Ok(cellx_run::history::read(&dir, &project, &report_id, limit.unwrap_or(20)))
}

/// Runs a report on the open workbook, unsaved changes included. The run
/// never saves the project; the book is marked as changed (tables, pivots and
/// pipeline checkpoints may be new). Each finished step is sent to the screen
/// as a `report-step` event.
#[tauri::command]
pub async fn run_report(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    runs: State<'_, ReportRunState>,
    report_id: String,
    dry_run: bool,
) -> CmdResult<RunRecord> {
    let project = {
        let book = lock(&state)?;
        let path = book.path.clone().filter(|p| is_project(p));
        path.ok_or("프로젝트(.cellx)로 저장한 뒤 실행할 수 있습니다")?
    };
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut slot = runs.0.lock();
        if slot.is_some() {
            return Err("이미 실행 중인 보고서가 있습니다".to_string());
        }
        *slot = Some(cancel.clone());
    }
    let mut options = RunOptions::new();
    options.report = Some(report_id);
    options.dry_run = dry_run;
    options.trigger = Trigger::Manual;
    options.if_open = IfOpen::ReadOnly;
    options.save = Some(false);
    options.cancel = cancel;
    options.on_step = StepHook(Some(Arc::new(move |step| {
        let _ = app.emit("report-step", step.clone());
    })));
    let record = {
        let book = state.inner().0.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let mut guard = book.lock().map_err(|_| "프로젝트를 쓸 수 없습니다".to_string())?;
            let mut assets = guard.assets();
            let record = cellx_run::runner::run_open(&mut guard.wb, &mut assets, &project, &options);
            if !options.dry_run {
                guard.pipelines = assets.pipelines;
                guard.connectors = assets.connectors;
                guard.transform_runs = assets.transform_runs;
                guard.dirty = true;
                guard.edits += 1;
            }
            Ok::<_, String>(record)
        })
        .await
    };
    *runs.0.lock() = None;
    record.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cancel_report_run(runs: State<'_, ReportRunState>) -> CmdResult<()> {
    if let Some(flag) = runs.0.lock().as_ref() {
        flag.store(true, Ordering::SeqCst);
    }
    Ok(())
}

#[derive(Serialize)]
pub struct OsTaskFileInfo {
    pub name: String,
    pub content: String,
}

#[derive(Serialize)]
pub struct OsTaskInfo {
    pub files: Vec<OsTaskFileInfo>,
    pub commands: Vec<String>,
    pub notes: Vec<String>,
    pub check_command: String,
}

/// What would be registered for the report on this computer.
fn os_task_of(state: &State<'_, AppState>, report_id: &str) -> CmdResult<(TaskSpec, TaskPlan)> {
    let book = lock(state)?;
    let path = book.path.clone().filter(|p| is_project(p)).ok_or("프로젝트(.cellx)로 저장한 뒤 등록할 수 있습니다")?;
    let report = book.reports.iter().find(|r| r.id == report_id).ok_or("보고서를 찾지 못했습니다")?;
    let schedule = report.schedule.clone().ok_or("보고서에 예약이 없습니다")?;
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    let spec = TaskSpec {
        id: report.id.clone(),
        title: report.name.clone(),
        exe: os_task::scheduler_exe(current, std::env::var_os("APPIMAGE")).display().to_string(),
        project: path.display().to_string(),
        schedule,
    };
    let plan = os_task::plan(Os::current(), &spec)?;
    Ok((spec, plan))
}

/// The registration text of 'register with the task scheduler'. The app
/// registers nothing itself.
#[tauri::command]
pub async fn report_os_task(state: State<'_, AppState>, report_id: String) -> CmdResult<OsTaskInfo> {
    let (_, plan) = os_task_of(&state, &report_id)?;
    Ok(OsTaskInfo {
        files: plan.files.into_iter().map(|f| OsTaskFileInfo { name: f.name, content: f.content }).collect(),
        commands: plan.commands,
        notes: plan.notes,
        check_command: plan.check_command,
    })
}

/// Saves the registration files into a folder the person chose.
#[tauri::command]
pub async fn save_report_os_task(state: State<'_, AppState>, report_id: String, dir: String) -> CmdResult<Vec<String>> {
    let (_, plan) = os_task_of(&state, &report_id)?;
    let paths = os_task::write_files(&plan, std::path::Path::new(&dir)).map_err(|e| e.to_string())?;
    Ok(paths.iter().map(|p| p.display().to_string()).collect())
}

/// 'Check registration': runs the registered command with `--dry-run` as its
/// own process, on the saved project file.
#[tauri::command]
pub async fn check_report_os_task(state: State<'_, AppState>, report_id: String) -> CmdResult<RunRecord> {
    let (spec, _) = os_task_of(&state, &report_id)?;
    // The book is not locked while the child runs.
    tauri::async_runtime::spawn_blocking(move || {
        let out = os_task::check_process(&spec).output().map_err(|e| e.to_string())?;
        cellx_run::schedule::parse_child_output(&String::from_utf8_lossy(&out.stdout)).ok_or_else(|| {
            let code = out.status.code().map(|c| c.to_string()).unwrap_or_else(|| "-".into());
            format!("점검 실행이 결과 없이 끝났습니다 (종료 코드 {code}): {}", String::from_utf8_lossy(&out.stderr).trim())
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn check_ref(key: &str) -> CmdResult<()> {
    if key.trim().is_empty() {
        return Err("웹후크 주소의 자격 증명 키가 비어 있습니다".to_string());
    }
    Ok(())
}

/// Keeps the webhook address in the OS credential store (never in the project).
#[tauri::command]
pub async fn set_webhook_address(credential_ref: String, address: String) -> CmdResult<()> {
    check_ref(&credential_ref)?;
    webhook::check_url(&address)?;
    credentials::store_secret(&credential_ref, webhook::WEBHOOK_ORIGIN, address.trim()).map_err(|e| e.to_string())
}

/// Whether an address is saved (OS store, or the environment variable a
/// scheduled run would use). The address itself is never sent to the screen.
#[tauri::command]
pub async fn has_webhook_address(credential_ref: String) -> CmdResult<bool> {
    if credential_ref.trim().is_empty() {
        return Ok(false);
    }
    let found = Credentials::os_store_then_env().secret_for(Some(&credential_ref), webhook::WEBHOOK_ORIGIN);
    Ok(matches!(found, Ok(Some(a)) if !a.trim().is_empty()))
}

#[tauri::command]
pub async fn delete_webhook_address(credential_ref: String) -> CmdResult<()> {
    check_ref(&credential_ref)?;
    credentials::delete_secret(&credential_ref).map_err(|e| e.to_string())
}

/// "시험 보내기": sends a test message with the saved address.
#[tauri::command]
pub async fn send_webhook_test(webhook: Webhook, report_name: String) -> CmdResult<()> {
    check_ref(&webhook.credential_ref)?;
    tauri::async_runtime::spawn_blocking(move || webhook::send_test(&webhook, &report_name, &Credentials::os_store_then_env()))
        .await
        .map_err(|e| e.to_string())?
}
