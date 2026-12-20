//! Carrying out one report of a project without the app window.
//!
//! Steps (design section 4.3): ① refresh connections ② cleaning pipelines
//! ③ quality rules ④ pivots and recalculation ⑤ outputs into temporary files
//! ⑥ save the project ⑦ move the outputs into place ⑧ history. Until ⑦ no
//! existing output file is touched; if anything before it fails, every
//! temporary file is removed and the old outputs stay as they were. If the
//! project cannot be saved, the outputs are not replaced either, so outputs
//! and project never disagree.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cellx_core::data::DataStore;
use cellx_core::project::{self, ProjectAssets, SavedTransformRun};
use cellx_core::report::{self, OnError, PathStamp, QualityPolicy, ReportOutput, ReportSpec, SpecProblem, Weekday};
use cellx_core::Workbook;
use chrono::{Datelike, Timelike};
use serde::{Deserialize, Serialize};

use crate::credentials::Credentials;
use crate::lock::{self, Acquired};
use crate::refresh;

/// Process exit codes, shown by task schedulers as the last result.
pub mod exit {
    /// Succeeded, possibly with warnings.
    pub const OK: i32 = 0;
    /// A step failed.
    pub const STEP_FAILED: i32 = 1;
    /// Bad arguments, report definition or project file.
    pub const INVALID: i32 = 2;
    /// Another run has the project, or the app has it open and `--if-open skip`.
    pub const BUSY: i32 = 3;
    /// A credential is missing or was refused.
    pub const CREDENTIAL: i32 = 4;
    /// Timed out or cancelled.
    pub const TIMEOUT: i32 = 5;
}

/// The default time limit of a run.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);

/// What a run does when the app has the project open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum IfOpen {
    /// Run from the saved file and write the outputs, but do not save the project.
    #[default]
    ReadOnly,
    /// Do not run (exit code 3).
    Skip,
}

/// What started a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Trigger {
    Manual,
    AppSchedule,
    OsSchedule,
    #[default]
    Cli,
}

impl Trigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Trigger::Manual => "manual",
            Trigger::AppSchedule => "app-schedule",
            Trigger::OsSchedule => "os-schedule",
            Trigger::Cli => "cli",
        }
    }
}

/// Called after each finished step (progress for the app's dialog).
#[derive(Clone, Default)]
pub struct StepHook(pub Option<Arc<dyn Fn(&StepRecord) + Send + Sync>>);

impl std::fmt::Debug for StepHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StepHook")
    }
}

impl PartialEq for StepHook {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

pub struct RunOptions {
    /// Progress: told of each step as it finishes.
    pub on_step: StepHook,
    /// The report's id or name; may be left out when the project has one report.
    pub report: Option<String>,
    /// `Some(false)`: do not save the project (`--no-save`); `None`: as the report says.
    pub save: Option<bool>,
    /// The folder relative output paths start from (default: the project's).
    pub out_dir: Option<PathBuf>,
    pub if_open: IfOpen,
    /// Check credentials, sources and output folders only: no network, no writes.
    pub dry_run: bool,
    pub timeout: Duration,
    pub trigger: Trigger,
    /// Set from elsewhere to stop the run (exit code 5).
    pub cancel: Arc<AtomicBool>,
    pub credentials: Credentials,
    /// Where run history goes (`None`: nowhere).
    pub data_dir: Option<PathBuf>,
    /// Wait between tries when moving an output into place fails.
    pub replace_retry: Duration,
}

impl RunOptions {
    /// A run from the command line: OS credential store then environment
    /// variables, history in the app's data folder.
    pub fn new() -> Self {
        RunOptions {
            on_step: StepHook::default(),
            report: None,
            save: None,
            out_dir: None,
            if_open: IfOpen::default(),
            dry_run: false,
            timeout: DEFAULT_TIMEOUT,
            trigger: Trigger::default(),
            cancel: Arc::new(AtomicBool::new(false)),
            credentials: Credentials::os_store_then_env(),
            data_dir: crate::history::default_data_dir(),
            replace_retry: Duration::from_secs(1),
        }
    }
}

impl Default for RunOptions {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Succeeded,
    Warning,
    Failed,
    /// Some outputs were moved into place and some were not.
    Partial,
    Skipped,
    Missed,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Ok,
    Warning,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct StepRecord {
    /// `refresh`, `pipeline`, `quality`, `pivots`, `recalc`, `output`, `save`, `replace`, `check`.
    pub kind: String,
    /// A connection, pipeline, data sheet or file.
    pub target: String,
    pub status: StepStatus,
    #[serde(default)]
    pub rows: Option<u64>,
    pub ms: u64,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct OutputRecord {
    pub path: String,
    pub target: String,
    #[serde(default)]
    pub bytes: Option<u64>,
    /// Moved into place.
    pub written: bool,
    #[serde(default)]
    pub error: Option<String>,
}

/// One run, as kept in the history. No data values.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RunRecord {
    pub run_id: String,
    pub report_id: String,
    pub report_name: String,
    pub project: String,
    pub trigger: String,
    #[serde(default)]
    pub dry_run: bool,
    /// Local time with its offset (RFC 3339).
    pub started_at: String,
    pub started_at_ms: u64,
    pub finished_at_ms: u64,
    pub status: RunStatus,
    pub exit_code: i32,
    #[serde(default)]
    pub steps: Vec<StepRecord>,
    #[serde(default)]
    pub outputs: Vec<OutputRecord>,
    pub project_saved: bool,
    /// Why the project was not saved, when it was meant to be.
    #[serde(default)]
    pub save_note: Option<String>,
    /// Why the run stopped.
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub problems: Vec<SpecProblem>,
    /// Why the webhook notice was not delivered. It never changes `status`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notify_error: Option<String>,
    #[serde(skip)]
    hook: StepHook,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl RunRecord {
    pub fn new(project: &Path, trigger: &str, dry_run: bool) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let started_at_ms = now_ms();
        RunRecord {
            run_id: format!("run-{started_at_ms}-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)),
            report_id: String::new(),
            report_name: String::new(),
            project: std::path::absolute(project).unwrap_or_else(|_| project.to_path_buf()).display().to_string(),
            trigger: trigger.into(),
            dry_run,
            started_at: chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
            started_at_ms,
            finished_at_ms: started_at_ms,
            status: RunStatus::Succeeded,
            exit_code: exit::OK,
            steps: Vec::new(),
            outputs: Vec::new(),
            project_saved: false,
            save_note: None,
            error: None,
            problems: Vec::new(),
            notify_error: None,
            hook: StepHook::default(),
        }
    }

    fn step(&mut self, kind: &str, target: &str, started: Instant, status: StepStatus, rows: Option<u64>, message: Option<String>) {
        let step = StepRecord {
            kind: kind.into(),
            target: target.into(),
            status,
            rows,
            ms: started.elapsed().as_millis() as u64,
            message,
        };
        if let Some(hook) = &self.hook.0 {
            hook(&step);
        }
        self.steps.push(step);
    }
}

/// Why a run stopped early.
struct Stop {
    code: i32,
    status: RunStatus,
    message: String,
}

fn stop(code: i32, message: impl Into<String>) -> Stop {
    let status = if code == exit::BUSY { RunStatus::Skipped } else { RunStatus::Failed };
    Stop { code, status, message: message.into() }
}

/// The stamp for now, in local time.
pub fn stamp_now() -> PathStamp {
    local_stamp(chrono::Local::now())
}

/// The local moment of a run, for path templates.
pub fn local_stamp(now: chrono::DateTime<chrono::Local>) -> PathStamp {
    PathStamp {
        year: now.year(),
        month: now.month(),
        day: now.day(),
        hour: now.hour(),
        minute: now.minute(),
        weekday: Weekday::from_index(now.weekday().num_days_from_monday()),
    }
}

/// Runs a report of the project file at `project`. Never panics on a bad
/// project or report; everything ends up in the returned record, whose
/// `exit_code` is the process's.
pub fn run(project: &Path, options: &RunOptions) -> RunRecord {
    run_with(project, options, None)
}

/// Runs a report on a workbook the app already holds open (unsaved changes
/// included), as 'run now' does. The project file is not read or locked and
/// never saved; `wb` and `assets` change as the run's steps do (refreshed
/// tables, pipeline checkpoints), so the caller treats the book as edited.
pub fn run_open(wb: &mut Workbook, assets: &mut ProjectAssets, project: &Path, options: &RunOptions) -> RunRecord {
    run_with(project, options, Some((wb, assets)))
}

fn run_with(project: &Path, options: &RunOptions, mut open: Option<(&mut Workbook, &mut ProjectAssets)>) -> RunRecord {
    let mut record = RunRecord::new(project, options.trigger.as_str(), options.dry_run);
    record.hook = options.on_step.clone();
    if let Some(r) = &options.report {
        // Until the project is read, the name given is the best id we have.
        if r.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            record.report_id = r.clone();
        }
    }
    let stamp = local_stamp(chrono::Local::now());
    let result = match open.as_mut() {
        Some((wb, assets)) => {
            // The app owns the project file: a save is never done from here.
            // (An empty note: not saving is expected, no warning.)
            let note = Some(String::new());
            run_opened(wb, assets, project, options, &mut record, &stamp, note)
        }
        None => run_project(project, options, &mut record, &stamp),
    };
    match result {
        Ok(warned) => {
            record.status = if warned { RunStatus::Warning } else { RunStatus::Succeeded };
            record.exit_code = exit::OK;
        }
        Err(s) => {
            // Stopped before the project was read (busy, say): name the
            // report from its definitions alone, so the history shows it.
            if record.report_name.is_empty() {
                if let Ok(reports) = project::read_reports(project) {
                    if let Ok(spec) = select_report(&reports, options.report.as_deref()) {
                        record.report_id = spec.id.clone();
                        record.report_name = spec.name.clone();
                    }
                }
            }
            record.status = s.status;
            record.exit_code = s.code;
            record.error = Some(s.message);
        }
    }
    record.finished_at_ms = now_ms();
    if !options.dry_run {
        send_notice(project, options, &mut record);
    }
    if !options.dry_run && !record.report_id.is_empty() {
        if let Some(dir) = &options.data_dir {
            // A history that cannot be written does not change the result.
            let _ = crate::history::append(dir, &record);
        }
    }
    record
}

/// The report's webhook notice, when its setting calls for one. A notice
/// that fails is written in the history only.
fn send_notice(project: &Path, options: &RunOptions, record: &mut RunRecord) {
    let Ok(reports) = project::read_reports(project) else { return };
    let Some(spec) = reports.iter().find(|r| r.id == record.report_id) else { return };
    let Some(webhook) = &spec.notify.webhook else { return };
    if let Err(e) = crate::webhook::notify(webhook, record, &options.credentials) {
        record.notify_error = Some(e);
    }
}

/// Lock, open, run, clean up. `Ok(true)`: succeeded with warnings.
fn run_project(project: &Path, options: &RunOptions, record: &mut RunRecord, stamp: &PathStamp) -> Result<bool, Stop> {
    if !project.is_file() {
        return Err(stop(exit::INVALID, format!("프로젝트 파일이 없습니다: {}", project.display())));
    }
    let mut _lock = None;
    let mut read_only = None;
    if !options.dry_run {
        match lock::acquire(project) {
            Ok(Acquired::Owner(l)) => _lock = Some(l),
            Ok(Acquired::OpenInApp) if options.if_open == IfOpen::Skip => {
                return Err(stop(exit::BUSY, "앱에서 프로젝트가 열려 있어 건너뛰었습니다"));
            }
            Ok(Acquired::OpenInApp) => {
                read_only = Some("앱에서 프로젝트가 열려 있어 저장하지 않았습니다 (증분 기준점도 저장되지 않음)".to_string());
            }
            Ok(Acquired::OtherRun) => return Err(stop(exit::BUSY, "다른 실행이 이 프로젝트를 쓰고 있어 건너뛰었습니다")),
            Err(e) => return Err(stop(exit::INVALID, format!("소유자 파일을 만들 수 없습니다: {e}"))),
        }
    }
    let (mut wb, mut assets) =
        project::open_project_assets(project).map_err(|e| stop(exit::INVALID, format!("프로젝트를 열 수 없습니다: {e}")))?;
    let work_dir = wb.data_path().and_then(Path::parent).map(Path::to_path_buf);
    let result = run_opened(&mut wb, &mut assets, project, options, record, stamp, read_only);
    drop(wb);
    // The folder the data file was unpacked into; only ever one under the temp folder.
    if let Some(dir) = work_dir.filter(|d| d.starts_with(std::env::temp_dir().join("cellx"))) {
        let _ = fs::remove_dir_all(dir);
    }
    result
}

fn select_report<'a>(reports: &'a [ReportSpec], wanted: Option<&str>) -> Result<&'a ReportSpec, Stop> {
    let names = || reports.iter().map(|r| format!("{} ({})", r.name, r.id)).collect::<Vec<_>>().join(", ");
    match wanted {
        Some(w) => reports
            .iter()
            .find(|r| r.id == w)
            .or_else(|| reports.iter().find(|r| r.name == w))
            .ok_or_else(|| stop(exit::INVALID, format!("보고서가 없습니다: {w}. 이 프로젝트의 보고서: {}", names()))),
        None => match reports {
            [] => Err(stop(exit::INVALID, "이 프로젝트에는 자동 보고서가 없습니다")),
            [one] => Ok(one),
            _ => Err(stop(exit::INVALID, format!("보고서를 고르세요 (--report): {}", names()))),
        },
    }
}

/// Stops the database work when the time is up or the run is cancelled.
struct Watchdog {
    expired: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    deadline: Instant,
    cancel: Arc<AtomicBool>,
}

impl Watchdog {
    fn start(wb: &Workbook, options: &RunOptions, connect_cancel: Arc<cellx_connect::Cancel>) -> Self {
        let expired = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let deadline = Instant::now() + options.timeout;
        let interrupt = wb.data_store().interrupt_handle();
        let (e, d, cancel) = (expired.clone(), done.clone(), options.cancel.clone());
        let thread = std::thread::Builder::new()
            .name("cellx-run-watchdog".into())
            .spawn(move || {
                while !d.load(Ordering::Acquire) {
                    if cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
                        e.store(true, Ordering::Release);
                        interrupt.interrupt();
                        connect_cancel.cancel();
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            })
            .ok();
        Watchdog { expired, done, thread, deadline, cancel: options.cancel.clone() }
    }

    fn is_over(&self) -> bool {
        self.expired.load(Ordering::Acquire) || self.cancel.load(Ordering::Acquire) || Instant::now() >= self.deadline
    }

    /// Between steps.
    fn check(&self) -> Result<(), Stop> {
        if self.is_over() {
            Err(timeout_stop(&self.cancel))
        } else {
            Ok(())
        }
    }

    /// A failed step: a timeout if the watchdog stopped it.
    fn classify(&self, code: i32, message: String) -> Stop {
        if self.is_over() {
            timeout_stop(&self.cancel)
        } else {
            stop(code, message)
        }
    }
}

fn timeout_stop(cancel: &AtomicBool) -> Stop {
    if cancel.load(Ordering::Acquire) {
        stop(exit::TIMEOUT, "실행이 취소되었습니다")
    } else {
        stop(exit::TIMEOUT, "시간 제한을 넘어 실행을 멈췄습니다")
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// A finished output waiting in its temporary file.
struct Pending {
    temp: PathBuf,
    dest: PathBuf,
    index: usize,
}

fn remove_temps(pending: &[Pending]) {
    for p in pending {
        let _ = fs::remove_file(&p.temp);
    }
}

fn temp_beside(dest: &Path, ext: &str) -> PathBuf {
    static ID: AtomicU64 = AtomicU64::new(1);
    let stem = dest.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "cellx".into());
    dest.with_file_name(format!(".{stem}.cellx-run-{}-{}.{ext}", std::process::id(), ID.fetch_add(1, Ordering::Relaxed)))
}

/// `name (2).ext`, `name (3).ext`, ...: the first that does not exist.
fn numbered(dest: &Path) -> PathBuf {
    if !dest.exists() {
        return dest.to_path_buf();
    }
    let stem = dest.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = dest.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..).map(|n| dest.with_file_name(format!("{stem} ({n}){ext}"))).find(|p| !p.exists()).unwrap_or_else(|| dest.to_path_buf())
}

/// Whether a file can be created in `dir` (or in the nearest folder above
/// it that exists, when `dir` is still to be made).
fn writable_folder(dir: &Path) -> Result<(), String> {
    let mut at = dir;
    while !at.exists() {
        at = at.parent().ok_or_else(|| format!("출력 폴더를 만들 수 없습니다: {}", dir.display()))?;
    }
    if !at.is_dir() {
        return Err(format!("출력 폴더 자리에 파일이 있습니다: {}", at.display()));
    }
    let probe = at.join(format!(".cellx-run-check-{}", std::process::id()));
    fs::write(&probe, b"").map_err(|e| format!("출력 폴더에 쓸 수 없습니다: {} ({e})", at.display()))?;
    let _ = fs::remove_file(probe);
    Ok(())
}

fn sheet_index(wb: &Workbook, name: &str) -> Option<u32> {
    let names = wb.sheet_names();
    names.iter().position(|s| s == name).or_else(|| names.iter().position(|s| s.eq_ignore_ascii_case(name))).map(|i| i as u32)
}

fn write_output(wb: &mut Workbook, output: &ReportOutput, temp: &Path) -> cellx_core::Result<()> {
    match output {
        ReportOutput::Workbook { sheets, data_sheets: true, .. } => wb.save_xlsx_with_data_sheets(temp, sheets.as_deref()),
        ReportOutput::Workbook { sheets, .. } => {
            let bytes = match sheets {
                Some(names) => wb.xlsx_bytes_of_sheets(names)?,
                None => wb.xlsx_bytes()?,
            };
            fs::write(temp, bytes)?;
            Ok(())
        }
        ReportOutput::DataSheet { table, encoding, .. } => wb.data().export_view(table, temp, encoding.as_deref(), None, &[]),
        ReportOutput::SheetCsv { sheet, encoding, .. } => {
            let index = sheet_index(wb, sheet).ok_or_else(|| cellx_core::CellxError::Project(format!("시트가 없습니다: {sheet}")))?;
            wb.export_sheet_csv(index, temp, encoding.as_deref())
        }
    }
}

/// The address a connection's secret is tied to.
fn secret_origin(connector: &cellx_core::project::SavedConnector) -> crate::Result<String> {
    match connector.source_type.as_str() {
        "rest_api" => {
            let url = reqwest::Url::parse(&connector.path).map_err(|e| crate::failed(format!("API 주소가 올바르지 않습니다: {e}")))?;
            Ok(refresh::url_origin(&url))
        }
        _ => Ok(refresh::db_source(connector)?.1),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_opened(
    wb: &mut Workbook,
    assets: &mut ProjectAssets,
    project: &Path,
    options: &RunOptions,
    record: &mut RunRecord,
    stamp: &PathStamp,
    read_only: Option<String>,
) -> Result<bool, Stop> {
    let spec = select_report(&assets.reports, options.report.as_deref())?.clone();
    record.report_id = spec.id.clone();
    record.report_name = spec.name.clone();

    let duplicates = report::duplicate_ids(&assets.reports);
    if duplicates.contains(&spec.id) {
        return Err(stop(exit::INVALID, format!("같은 id의 보고서가 여럿 있습니다: {}", spec.id)));
    }
    let problems = spec.validate(wb, &assets.pipelines, &assets.connectors, Some(project));
    if !problems.is_empty() {
        let first = format!("{}: {}", problems[0].field, problems[0].message);
        record.problems = problems;
        return Err(stop(exit::INVALID, format!("보고서 정의에 문제가 있습니다 ({}개). {first}", record.problems.len())));
    }
    let order = spec.pipeline_order(&assets.pipelines).map_err(|e| stop(exit::INVALID, e))?;

    let project_name = project.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let base = match &options.out_dir {
        Some(d) => d.clone(),
        None => project.parent().map(Path::to_path_buf).unwrap_or_default(),
    };
    let mut destinations = Vec::with_capacity(spec.outputs.len());
    for output in &spec.outputs {
        destinations.push(report::expand_path(output.path(), stamp, &spec.name, &project_name, &base).map_err(|e| stop(exit::INVALID, e))?);
    }
    let refresh_list = spec.connectors_to_refresh(&assets.connectors);

    if options.dry_run {
        return dry_run(&spec, assets, &refresh_list, &destinations, options, record);
    }

    let connect_cancel = cellx_connect::Cancel::new();
    let watchdog = Watchdog::start(wb, options, connect_cancel.clone());
    let mut warned = false;
    let mut touched: Vec<String> = Vec::new();

    // ① Refresh.
    if !refresh_list.is_empty() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| stop(exit::STEP_FAILED, format!("실행 환경을 만들 수 없습니다: {e}")))?;
        for i in refresh_list {
            watchdog.check()?;
            let started = Instant::now();
            let mut connector = assets.connectors[i].clone();
            let result = runtime.block_on(refresh::refresh_connector(wb, &mut connector, false, &options.credentials, &connect_cancel));
            match result {
                Ok(table) => {
                    record.step("refresh", &connector.name, started, StepStatus::Ok, Some(table.rows), None);
                    touched.push(connector.table_name.clone());
                    assets.connectors[i] = connector;
                }
                Err(e) => {
                    let code = if e.is_credential() { exit::CREDENTIAL } else { exit::STEP_FAILED };
                    let mut message = e.to_string();
                    if e.is_credential() {
                        message.push_str(" — 앱에서 이 연결을 열어 비밀번호를 다시 저장하거나 환경 변수를 설정하세요");
                    } else if matches!(e, crate::RefreshError::SchemaDrift(_)) {
                        message.push_str(" — 창 없는 실행은 열 구조 변경을 받아들이지 않습니다. 앱에서 새로 고쳐 확인하세요");
                    }
                    let over = watchdog.is_over();
                    let status = if spec.on_refresh_error == OnError::Continue && !over { StepStatus::Warning } else { StepStatus::Failed };
                    record.step("refresh", &connector.name, started, status, None, Some(message.clone()));
                    if over || spec.on_refresh_error == OnError::Fail {
                        return Err(watchdog.classify(code, format!("'{}' 새로 고침 실패: {message}", connector.name)));
                    }
                    warned = true;
                }
            }
        }
    }

    // ② Cleaning pipelines, each after the ones it reads.
    for index in order {
        watchdog.check()?;
        let run = &spec.pipelines[index];
        let started = Instant::now();
        let Some(saved) = assets.pipelines.iter_mut().find(|p| p.id == run.pipeline_id) else {
            return Err(stop(exit::INVALID, format!("저장된 정리 파이프라인이 없습니다: {}", run.pipeline_id)));
        };
        let checkpoint = if run.incremental && saved.incremental_output_table.as_deref() == Some(run.output_table.as_str()) {
            saved.last_incremental_source_rid.zip(saved.incremental_source_signature.clone())
        } else {
            None
        };
        let pipeline = saved.pipeline.clone();
        let data = wb.data();
        let result = data.plan_transform(&pipeline).and_then(|_| {
            if run.incremental {
                let (rid, signature) = match &checkpoint {
                    Some((rid, signature)) => (Some(*rid), Some(signature.as_str())),
                    None => (None, None),
                };
                data.execute_transform_incremental(&run.output_table, &pipeline, rid, signature)
            } else {
                data.execute_transform(&run.output_table, &pipeline).and_then(|table| {
                    let watermark = data.max_row_id(&pipeline.source_table)?;
                    let signature = data.source_signature(&pipeline.source_table, watermark)?;
                    Ok(cellx_core::data::IncrementalRun { table, watermark, signature, full: true })
                })
            }
        });
        match result {
            Ok(done) => {
                data.mark_changed(&run.output_table);
                saved.incremental_output_table = Some(run.output_table.clone());
                saved.last_incremental_source_rid = Some(done.watermark);
                saved.incremental_source_signature = Some(done.signature);
                let rows = data.table_info(&run.output_table).map(|t| t.rows).unwrap_or(done.table.rows);
                let label = saved.name.clone();
                assets.transform_runs.push(SavedTransformRun {
                    id: format!("{}-{index}", record.run_id),
                    pipeline_id: run.pipeline_id.clone(),
                    output_table: run.output_table.clone(),
                    pipeline: Some(pipeline),
                    status: "completed".into(),
                    phase: "완료".into(),
                    incremental: run.incremental,
                    result_rows: Some(rows),
                    error: None,
                    started_at_ms: record.started_at_ms,
                    finished_at_ms: Some(now_ms()),
                });
                if assets.transform_runs.len() > 100 {
                    let remove = assets.transform_runs.len() - 100;
                    assets.transform_runs.drain(0..remove);
                }
                record.step("pipeline", &label, started, StepStatus::Ok, Some(rows), None);
                touched.push(run.output_table.clone());
            }
            Err(e) => {
                let label = saved.name.clone();
                record.step("pipeline", &label, started, StepStatus::Failed, None, Some(e.to_string()));
                return Err(watchdog.classify(exit::STEP_FAILED, format!("정리 파이프라인 '{label}' 실패: {e}")));
            }
        }
    }

    // ③ Quality rules of the data sheets this run made or writes out.
    if spec.quality != QualityPolicy::Ignore {
        for output in &spec.outputs {
            if let ReportOutput::DataSheet { table, .. } = output {
                touched.push(table.clone());
            }
        }
        let mut seen = std::collections::HashSet::new();
        for table in touched.iter().filter(|t| seen.insert(t.to_lowercase())) {
            let rules = wb.quality_rules(table);
            if rules.is_empty() {
                continue;
            }
            watchdog.check()?;
            let started = Instant::now();
            match wb.data().check_quality(table, &rules) {
                Ok(report) if report.failed_rows == 0 => {
                    record.step("quality", table, started, StepStatus::Ok, Some(0), None);
                }
                Ok(report) => {
                    let message = format!("규칙을 어긴 행 {}개 (전체 {}행)", report.failed_rows, report.rows);
                    if spec.quality == QualityPolicy::Fail {
                        record.step("quality", table, started, StepStatus::Failed, Some(report.failed_rows), Some(message.clone()));
                        return Err(stop(exit::STEP_FAILED, format!("'{table}' 품질 검사 실패: {message}")));
                    }
                    record.step("quality", table, started, StepStatus::Warning, Some(report.failed_rows), Some(message));
                    warned = true;
                }
                Err(e) => {
                    record.step("quality", table, started, StepStatus::Failed, None, Some(e.to_string()));
                    return Err(watchdog.classify(exit::STEP_FAILED, format!("'{table}' 품질 검사를 할 수 없습니다: {e}")));
                }
            }
        }
    }

    // ④ Pivots, then formulas (data sheet functions included).
    watchdog.check()?;
    if spec.refresh_pivots && !wb.pivots().is_empty() {
        let started = Instant::now();
        if let Err(e) = wb.refresh_pivots() {
            record.step("pivots", "", started, StepStatus::Failed, None, Some(e.to_string()));
            return Err(watchdog.classify(exit::STEP_FAILED, format!("피벗을 새로 고칠 수 없습니다: {e}")));
        }
        record.step("pivots", "", started, StepStatus::Ok, Some(wb.pivots().len() as u64), None);
    }
    let started = Instant::now();
    let failure = match wb.recalc() {
        Ok(stats) if stats.not_converged => Some(format!(
            "{}회 계산 후에도 데이터 시트 또는 데이터 표 결과가 수렴하지 않았습니다. 순환 참조를 확인하세요.",
            stats.passes
        )),
        Ok(_) => None,
        Err(e) => Some(e.to_string()),
    };
    if let Some(reason) = failure {
        record.step("recalc", "", started, StepStatus::Failed, None, Some(reason.clone()));
        return Err(watchdog.classify(exit::STEP_FAILED, format!("다시 계산할 수 없습니다: {reason}")));
    }
    record.step("recalc", "", started, StepStatus::Ok, None, None);

    // ⑤ Every output into a temporary file beside its destination.
    let mut pending: Vec<Pending> = Vec::new();
    for (index, (output, dest)) in spec.outputs.iter().zip(&destinations).enumerate() {
        if let Err(s) = watchdog.check() {
            remove_temps(&pending);
            return Err(s);
        }
        let started = Instant::now();
        let dest = match output.overwrite() {
            report::Overwrite::Number => numbered(dest),
            report::Overwrite::Keep if dest.exists() => {
                let message = format!("이미 있는 파일이라 쓰지 않았습니다 (덮어쓰기 안 함): {}", dest.display());
                record.step("output", &dest.display().to_string(), started, StepStatus::Failed, None, Some(message.clone()));
                remove_temps(&pending);
                return Err(stop(exit::STEP_FAILED, message));
            }
            _ => dest.clone(),
        };
        let temp = temp_beside(&dest, output.extension());
        let written = dest
            .parent()
            .map(|d| fs::create_dir_all(d).map_err(cellx_core::CellxError::from))
            .unwrap_or(Ok(()))
            .and_then(|_| write_output(wb, output, &temp));
        match written {
            Ok(()) => {
                let bytes = fs::metadata(&temp).map(|m| m.len()).ok();
                record.step("output", &dest.display().to_string(), started, StepStatus::Ok, None, None);
                record.outputs.push(OutputRecord { path: dest.display().to_string(), target: output.target(), bytes, written: false, error: None });
                pending.push(Pending { temp, dest, index });
            }
            Err(e) => {
                let _ = fs::remove_file(&temp);
                remove_temps(&pending);
                record.step("output", &dest.display().to_string(), started, StepStatus::Failed, None, Some(e.to_string()));
                return Err(watchdog.classify(exit::STEP_FAILED, format!("출력 {}을(를) 쓸 수 없습니다: {e}", index + 1)));
            }
        }
    }

    // ⑥ Save the project, so the next run continues from this one.
    let save = options.save.unwrap_or(spec.save_project);
    if let Err(s) = watchdog.check() {
        remove_temps(&pending);
        return Err(s);
    }
    if save {
        if let Some(note) = read_only {
            if !note.is_empty() {
                record.save_note = Some(note);
                warned = true;
            }
        } else {
            let started = Instant::now();
            if let Err(e) = project::save_project_assets(wb, project, assets) {
                remove_temps(&pending);
                record.step("save", &project.display().to_string(), started, StepStatus::Failed, None, Some(e.to_string()));
                return Err(stop(exit::STEP_FAILED, format!("프로젝트를 저장하지 못해 출력 파일을 바꾸지 않았습니다: {e}")));
            }
            record.project_saved = true;
            record.step("save", &project.display().to_string(), started, StepStatus::Ok, None, None);
        }
    }
    drop(watchdog);

    // ⑦ Move the outputs into place. Nothing can make several renames one,
    // so a failure here leaves the run partial and says which files.
    let mut failed = 0;
    for p in &pending {
        let started = Instant::now();
        let mut result = DataStore::replace_export_file(&p.temp, &p.dest);
        for _ in 0..3 {
            if result.is_ok() {
                break;
            }
            std::thread::sleep(options.replace_retry);
            result = DataStore::replace_export_file(&p.temp, &p.dest);
        }
        let out = &mut record.outputs[p.index];
        match result {
            Ok(()) => out.written = true,
            Err(e) => {
                let _ = fs::remove_file(&p.temp);
                out.error = Some(e.to_string());
                failed += 1;
                record.step("replace", &p.dest.display().to_string(), started, StepStatus::Failed, None, Some(e.to_string()));
            }
        }
    }
    if failed > 0 {
        let message = format!("출력 {}개 중 {failed}개를 제자리에 놓지 못했습니다 (파일이 다른 프로그램에서 열려 있을 수 있음)", pending.len());
        return Err(Stop { code: exit::STEP_FAILED, status: if failed == pending.len() { RunStatus::Failed } else { RunStatus::Partial }, message });
    }
    Ok(warned)
}

/// `--dry-run`: what a run would need, without the network or writing.
fn dry_run(
    spec: &ReportSpec,
    assets: &ProjectAssets,
    refresh_list: &[usize],
    destinations: &[PathBuf],
    options: &RunOptions,
    record: &mut RunRecord,
) -> Result<bool, Stop> {
    let mut warned = false;
    let mut first_failure: Option<Stop> = None;
    let mut fail = |record: &mut RunRecord, target: &str, started: Instant, code: i32, message: String| {
        record.step("check", target, started, StepStatus::Failed, None, Some(message.clone()));
        if first_failure.is_none() {
            first_failure = Some(stop(code, message));
        }
    };
    for &i in refresh_list {
        let c = &assets.connectors[i];
        let started = Instant::now();
        if c.source_type == "local_file" {
            if Path::new(&c.path).is_file() {
                record.step("check", &c.name, started, StepStatus::Ok, None, None);
            } else {
                fail(record, &c.name, started, exit::STEP_FAILED, format!("원본 파일이 없습니다: {}", c.path));
            }
            continue;
        }
        if c.source_type == "local_folder" {
            match refresh::folder_files(c) {
                Ok(_) => record.step("check", &c.name, started, StepStatus::Ok, None, None),
                Err(e) => fail(record, &c.name, started, exit::STEP_FAILED, e.to_string()),
            }
            continue;
        }
        let Some(key) = c.credential_ref.as_deref() else {
            record.step("check", &c.name, started, StepStatus::Ok, None, None);
            continue;
        };
        match secret_origin(c).and_then(|origin| options.credentials.secret_for(Some(key), &origin)) {
            Ok(Some(_)) => record.step("check", &c.name, started, StepStatus::Ok, None, None),
            Ok(None) => {
                warned = true;
                record.step("check", &c.name, started, StepStatus::Warning, None, Some("저장된 비밀번호·토큰이 없습니다. 없이 접속합니다".into()));
            }
            Err(e) => {
                let code = if e.is_credential() { exit::CREDENTIAL } else { exit::STEP_FAILED };
                fail(record, &c.name, started, code, e.to_string());
            }
        }
    }
    for (output, dest) in spec.outputs.iter().zip(destinations) {
        let started = Instant::now();
        let target = dest.display().to_string();
        if output.overwrite() == report::Overwrite::Keep && dest.exists() {
            fail(record, &target, started, exit::STEP_FAILED, format!("이미 있는 파일입니다 (덮어쓰기 안 함): {target}"));
            continue;
        }
        match dest.parent().map(writable_folder).unwrap_or(Ok(())) {
            Ok(()) => record.step("check", &target, started, StepStatus::Ok, None, None),
            Err(message) => fail(record, &target, started, exit::STEP_FAILED, message),
        }
    }
    match first_failure {
        Some(s) => Err(s),
        None => Ok(warned),
    }
}
