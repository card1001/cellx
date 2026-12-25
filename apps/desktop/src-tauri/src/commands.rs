//! Tauri commands. The UI never talks to IronCalc or DuckDB directly: every call
//! goes through these functions, which run on Tauri's worker threads.

use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

use cellx_core::data::{ColumnFilter, Page, Sort, TableInfo};
use cellx_core::project;
use cellx_core::refs::Axis;
use cellx_core::workbook::{CellDetail, CellRange, Direction, RecalcStats, SelectionStats, SheetLayout, Viewport};
use cellx_core::Workbook;
use serde::Serialize;
use tauri::State;

use crate::recovery::RecoveryState;
use cellx_core::project::{SavedConnector, SavedPipeline, SavedTransformRun};

pub struct Book {
    pub(crate) wb: Workbook,
    pub(crate) path: Option<PathBuf>,
    pub(crate) dirty: bool,
    /// Counts changes, so autosave knows whether there is anything new.
    pub(crate) edits: u64,
    pub(crate) pipelines: Vec<SavedPipeline>,
    pub(crate) connectors: Vec<SavedConnector>,
    pub(crate) transform_runs: Vec<SavedTransformRun>,
    /// Automatic report definitions, kept as they were opened.
    pub(crate) reports: Vec<cellx_core::report::ReportSpec>,
    /// The app's hold on the open project file (`~$이름.cellx`), so a headless
    /// `run` knows the app has it open. Released when the project is closed.
    pub(crate) hold: Option<cellx_run::lock::AppHold>,
    /// The Power Query queries of the opened xlsx (`customXml` DataMashup),
    /// for 데이터 → Power Query 가져오기.
    pub(crate) mashup: Option<cellx_core::powerquery::Mashup>,
}

impl Book {
    /// What XLSX cannot keep, by name for the export dialog. Empty: XLSX is a full save.
    /// Power Query is absent on purpose: XLSX keeps the opened file's query parts.
    pub(crate) fn project_features(&self, has_tables: bool) -> Vec<&'static str> {
        let wb = &self.wb;
        let mut items = Vec::new();
        if has_tables { items.push("Data"); }
        if wb.bridge_formula_count() > 0 { items.push("Formulas"); }
        if !wb.dashboards().is_empty() { items.push("Dashboard"); }
        if wb.has_timelines() { items.push("Timeline"); }
        if wb.has_treemaps() { items.push("Treemap"); }
        if !wb.data_model().is_empty() { items.push("Data Model"); }
        if !wb.solver_models().is_empty() { items.push("Solver"); }
        if !self.connectors.is_empty() { items.push("Connections"); }
        if !self.pipelines.is_empty() || !self.transform_runs.is_empty() { items.push("Pipelines"); }
        if !self.reports.is_empty() { items.push("Reports"); }
        // Pivots on data sheets and quality rules have no label of their own.
        if items.is_empty() && wb.has_project_metadata() { items.push("Project settings"); }
        items
    }

    fn needs_project(&self, has_tables: bool) -> bool {
        !self.project_features(has_tables).is_empty()
    }

    /// What the project file keeps beside the workbook.
    pub fn assets(&self) -> project::ProjectAssets {
        project::ProjectAssets {
            pipelines: self.pipelines.clone(),
            connectors: self.connectors.clone(),
            transform_runs: self.transform_runs.clone(),
            reports: self.reports.clone(),
            power_query: self.mashup.clone(),
        }
    }

    pub fn new() -> cellx_core::Result<Self> {
        Ok(Book { wb: Workbook::new()?, path: None, dirty: false, edits: 0, pipelines: Vec::new(), connectors: Vec::new(), transform_runs: Vec::new(), reports: Vec::new(), hold: None, mashup: None })
    }

    pub fn open(path: &Path) -> cellx_core::Result<Self> {
        Self::open_with_password(path, None)
    }

    /// Opens a file that may be encrypted; its password is kept for saving.
    pub fn open_with_password(path: &Path, password: Option<&str>) -> cellx_core::Result<Self> {
        let (mut wb, assets) = if is_project(path) {
            project::open_project_with_password(path, password)?
        } else {
            let wb = Workbook::open_xlsx_with_password(path, password)?;
            // A package that cannot be read only means no import is offered.
            let mashup = std::fs::read(path)
                .ok()
                .and_then(|bytes| {
                    let plain = cellx_core::crypt::decrypt(&bytes, password).ok()?;
                    let package = plain.as_ref().map_or(bytes.as_slice(), |p| p.as_slice());
                    cellx_core::powerquery::read_mashup_from_xlsx(package).ok().flatten()
                })
                .filter(|m| !m.queries.is_empty());
            (wb, project::ProjectAssets { power_query: mashup, ..Default::default() })
        };
        let project::ProjectAssets { pipelines, connectors, transform_runs, reports, power_query: mashup } = assets;
        wb.recalc()?;
        Ok(Book { wb, path: Some(path.to_path_buf()), dirty: false, edits: 0, pipelines, connectors, transform_runs, reports, hold: None, mashup })
    }

    /// Marks the project at `path` as open in the app; other paths hold nothing.
    /// Failing to (a read-only folder) only means a run cannot tell.
    pub fn hold_project(&mut self) {
        self.hold = match &self.path {
            Some(p) if is_project(p) => cellx_run::lock::hold_for_app(p).ok().flatten(),
            _ => None,
        };
    }
}

use crate::data_jobs::{self, DataJobState};

/// The open workbook. Commands run off the UI thread, so several can wait for
/// it at once; a fair lock hands it over in arrival order, so an edit and the
/// read that follows it never swap places.
pub struct AppState(pub Arc<BookLock>);

pub struct BookLock(parking_lot::FairMutex<Option<Book>>);

/// The book was closed: the app is ending. (The fair lock is not poisoned by a panic.)
#[derive(Debug)]
pub struct LockError;

impl BookLock {
    pub fn new(book: Book) -> Self {
        Self(parking_lot::FairMutex::new(Some(book)))
    }

    pub fn lock(&self) -> Result<parking_lot::MappedFairMutexGuard<'_, Book>, LockError> {
        parking_lot::FairMutexGuard::try_map(self.0.lock(), Option::as_mut).map_err(|_| LockError)
    }

    /// Closes the open book as the app ends, so that its working data does not
    /// stay on the disk. A long job still using it is not waited for: the next
    /// start removes what it leaves.
    pub fn close(&self) {
        // Not replaced by an empty book: that has a folder of its own, which
        // nothing would remove as the process ends.
        if let Some(mut book) = self.0.try_lock() {
            *book = None;
        }
    }
}

pub(crate) type CmdResult<T> = Result<T, String>;

static ACTIVE_LOCALE: OnceLock<RwLock<String>> = OnceLock::new();

pub(crate) fn active_locale() -> String {
    ACTIVE_LOCALE
        .get_or_init(|| RwLock::new("ko-KR".to_string()))
        .read()
        .map(|locale| locale.clone())
        .unwrap_or_else(|_| "ko-KR".to_string())
}

pub(crate) fn err(e: impl std::fmt::Display + 'static) -> String {
    if let Some(core_error) = (&e as &dyn Any).downcast_ref::<cellx_core::CellxError>() {
        core_error.localized_message(&active_locale())
    } else {
        e.to_string()
    }
}

#[tauri::command]
pub async fn set_locale(locale: String) -> CmdResult<()> {
    let normalized = if locale.to_ascii_lowercase().starts_with("ko") {
        "ko-KR"
    } else if locale.to_ascii_lowercase().starts_with("ja") {
        "ja-JP"
    } else if locale.eq_ignore_ascii_case("zh-TW")
        || locale.to_ascii_lowercase().starts_with("zh-hant")
        || locale.eq_ignore_ascii_case("zh-HK")
    {
        "zh-TW"
    } else if locale.to_ascii_lowercase().starts_with("zh") {
        "zh-CN"
    } else {
        "en-US"
    };
    let mut current = ACTIVE_LOCALE
        .get_or_init(|| RwLock::new("ko-KR".to_string()))
        .write()
        .map_err(|_| "Unable to update application language".to_string())?;
    *current = normalized.to_string();
    Ok(())
}

pub(crate) fn lock<'a>(state: &'a State<'_, AppState>) -> CmdResult<parking_lot::MappedFairMutexGuard<'a, Book>> {
    state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다. 앱을 다시 시작하세요".to_string())
}

/// Runs an edit and marks the book as changed.
pub(crate) fn edit<T>(state: &State<'_, AppState>, f: impl FnOnce(&mut Workbook) -> cellx_core::Result<T>) -> CmdResult<T> {
    let mut book = lock(state)?;
    let out = f(&mut book.wb).map_err(err)?;
    book.dirty = true;
    book.edits += 1;
    Ok(out)
}

pub(crate) fn read<T>(state: &State<'_, AppState>, f: impl FnOnce(&mut Workbook) -> cellx_core::Result<T>) -> CmdResult<T> {
    let mut book = lock(state)?;
    f(&mut book.wb).map_err(err)
}

#[derive(Serialize)]
pub struct BookInfo {
    needs_project: bool,
    sheets: Vec<String>,
    tables: Vec<TableInfo>,
    path: Option<String>,
    dirty: bool,
    can_undo: bool,
    can_redo: bool,
    font: (String, f64),
    /// Per sheet: is it protected (시트 보호)?
    protected: Vec<bool>,
    /// Per sheet: hidden, tab color.
    tabs: Vec<cellx_core::sheets::SheetTab>,
    /// 통합 문서 보호 (구조), and whether it has a password.
    book_protected: bool,
    book_password: bool,
    /// 1904 날짜 체계.
    date1904: bool,
    /// 반복 계산.
    iterate: bool,
    /// 반복 계산의 최대 반복 횟수와 최대 변화(꺼져 있으면 Excel 기본값).
    iterate_count: i32,
    iterate_delta: f64,
    /// Power Query queries in the opened xlsx (0 when none).
    power_queries: usize,
    /// 암호 설정: saved files are encrypted.
    encrypted: bool,
    /// Why XLSX would only be a copy (see [`Book::project_features`]).
    project_only: Vec<&'static str>,
    /// What the opened file has that saving it will lose; see `lostLabel`.
    lost: Vec<&'static str>,
}

pub(crate) fn info(book: &mut Book) -> CmdResult<BookInfo> {
    let tables = book.wb.tables().map_err(err)?;
    Ok(BookInfo {
        needs_project: book.needs_project(!tables.is_empty()),
        encrypted: book.wb.password().is_some(),
        project_only: book.project_features(!tables.is_empty()),
        lost: book.wb.lost_on_save().to_vec(),
        sheets: book.wb.sheet_names(),
        tables,
        path: book.path.as_ref().map(|p| p.display().to_string()),
        dirty: book.dirty,
        can_undo: book.wb.can_undo(),
        can_redo: book.wb.can_redo(),
        protected: (0..book.wb.sheet_names().len() as u32).map(|i| book.wb.protection(i).protected).collect(),
        font: book.wb.workbook_font(),
        tabs: book.wb.sheet_tabs(),
        book_protected: book.wb.book_protection().is_some(),
        book_password: book.wb.book_protection().is_some_and(|p| p.hash.is_some() || p.legacy.is_some()),
        date1904: book.wb.date1904(),
        iterate: book.wb.iteration().is_some(),
        iterate_count: book.wb.iteration().unwrap_or_default().count,
        iterate_delta: book.wb.iteration().unwrap_or_default().delta,
        power_queries: book.mashup.as_ref().map_or(0, |m| m.queries.len()),
    })
}

pub(crate) fn is_project(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cellx"))
}

// ---------------------------------------------------------------- book and files

#[tauri::command]
pub async fn book_info(state: State<'_, AppState>) -> CmdResult<BookInfo> {
    let mut book = lock(&state)?;
    info(&mut book)
}

#[tauri::command]
pub async fn new_book(state: State<'_, AppState>, recovery: State<'_, RecoveryState>) -> CmdResult<BookInfo> {
    let mut book = lock(&state)?;
    *book = Book::new().map_err(err)?;
    if let Ok(mut r) = recovery.0.lock() {
        r.clear();
    }
    info(&mut book)
}

#[tauri::command]
pub async fn open_file(
    state: State<'_, AppState>,
    recovery: State<'_, RecoveryState>,
    path: String,
    password: Option<String>,
) -> CmdResult<BookInfo> {
    let password = password.map(cellx_core::crypt::Password::new);
    let opened = Book::open_with_password(Path::new(&path), password.as_ref().map(|p| p.as_str()))
        .map_err(crate::password_commands::open_error)?;
    let mut book = lock(&state)?;
    *book = opened;
    book.hold_project();
    if let Ok(mut r) = recovery.0.lock() {
        r.clear();
    }
    info(&mut book)
}

/// Which of the recent files are still there.
#[tauri::command]
pub async fn files_exist(paths: Vec<String>) -> Vec<bool> {
    paths.iter().map(|p| Path::new(p).is_file()).collect()
}

#[tauri::command]
pub async fn save_file(
    state: State<'_, AppState>, recovery: State<'_, RecoveryState>, path: String, export_only: bool,
) -> CmdResult<BookInfo> {
    let mut book = lock(&state)?;
    save_book(&mut book, &recovery, PathBuf::from(path), export_only)
}

pub(crate) fn save_book(book: &mut Book, recovery: &RecoveryState, p: PathBuf, export_only: bool) -> CmdResult<BookInfo> {
    if is_project(&p) {
        let assets = book.assets();
        project::save_project_assets(&mut book.wb, &p, &assets).map_err(err)?;
    } else {
        check_xlsx_path(&p)?;
        // The UI snapshot might predate an import. Never silently commit a partial save.
        if !export_only && book.needs_project(!book.wb.data_store().table_names().map_err(err)?.is_empty()) {
            return Err("데이터와 설정을 보존하려면 .cellx 프로젝트로 저장하세요.".into());
        }
        book.wb.save_xlsx(&p).map_err(err)?;
        if export_only {
            return info(book);
        }
    }
    book.path = Some(p);
    book.wb.saved_without_the_rest();
    book.hold_project();
    book.dirty = false;
    if let Ok(mut r) = recovery.0.lock() {
        r.clear();
    }
    info(book)
}

fn check_xlsx_path(path: &Path) -> CmdResult<()> {
    if path.extension().and_then(|e| e.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("xlsx")) {
        Ok(())
    } else {
        Err("Excel 파일의 확장자는 .xlsx여야 합니다.".into())
    }
}

/// xlsx로 저장하면서 데이터 시트도 탭으로 넣습니다(값만, 1,048,575행마다 나눔).
/// 행을 흘려 쓰는 데이터 작업이라 진행률을 보고 취소할 수 있습니다.
#[tauri::command]
pub async fn save_xlsx_with_data_sheets(
    state: State<'_, AppState>,
    jobs: State<'_, DataJobState>,
    path: String,
) -> CmdResult<BookInfo> {
    let p = PathBuf::from(&path);
    check_xlsx_path(&p)?;
    data_jobs::run(&state, &jobs, "export", file_label(&path), false, |wb| wb.save_xlsx_with_data_sheets(&p, None))?;
    // Value tabs cannot restore the data model. Keep the active book and recovery copy.
    let mut book = lock(&state)?;
    info(&mut book)
}

/// 다른 이름으로 저장 → CSV UTF-8: 활성 시트 하나를 표시 값으로 씁니다(프로젝트 저장 경로는 바뀌지 않음).
#[tauri::command]
pub async fn export_sheet_csv(state: State<'_, AppState>, sheet: u32, path: String, encoding: Option<String>) -> CmdResult<()> {
    read(&state, |wb| wb.export_sheet_csv(sheet, Path::new(&path), encoding.as_deref()))
}

#[tauri::command]
pub async fn function_names() -> Vec<String> {
    Workbook::function_names()
}

// ---------------------------------------------------------------- sheets

#[tauri::command]
pub async fn add_sheet(state: State<'_, AppState>) -> CmdResult<BookInfo> {
    let mut book = lock(&state)?;
    book.wb.add_sheet().map_err(err)?;
    book.dirty = true;
    book.edits += 1;
    info(&mut book)
}

#[tauri::command]
pub async fn rename_sheet(state: State<'_, AppState>, sheet: u32, name: String) -> CmdResult<BookInfo> {
    let mut book = lock(&state)?;
    book.wb.rename_sheet(sheet, &name).map_err(err)?;
    book.dirty = true;
    book.edits += 1;
    info(&mut book)
}

#[tauri::command]
pub async fn delete_sheet(state: State<'_, AppState>, sheet: u32) -> CmdResult<BookInfo> {
    let mut book = lock(&state)?;
    book.wb.delete_sheet(sheet).map_err(err)?;
    book.dirty = true;
    book.edits += 1;
    info(&mut book)
}

// ---------------------------------------------------------------- reading the grid

#[tauri::command]
pub async fn layout(state: State<'_, AppState>, sheet: u32) -> CmdResult<SheetLayout> {
    read(&state, |wb| wb.layout(sheet))
}

#[tauri::command]
pub async fn viewport(
    state: State<'_, AppState>,
    sheet: u32,
    row0: i32,
    col0: i32,
    row1: i32,
    col1: i32,
    formulas: Option<bool>,
) -> CmdResult<Viewport> {
    read(&state, |wb| {
        if formulas == Some(true) {
            wb.viewport_formulas(sheet, row0, col0, row1, col1)
        } else {
            wb.viewport(sheet, row0, col0, row1, col1)
        }
    })
}

#[tauri::command]
pub async fn cell_detail(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<CellDetail> {
    read(&state, |wb| wb.detail(sheet, row, col))
}

#[tauri::command]
pub async fn selection_stats(state: State<'_, AppState>, sheet: u32, range: CellRange) -> CmdResult<SelectionStats> {
    read(&state, |wb| wb.selection_stats(sheet, range))
}

#[tauri::command]
pub async fn navigate_edge(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, dir: Direction) -> CmdResult<(i32, i32)> {
    read(&state, |wb| wb.navigate_edge(sheet, row, col, dir))
}

#[tauri::command]
pub async fn current_region(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<CellRange> {
    read(&state, |wb| wb.current_region(sheet, row, col))
}

#[tauri::command]
pub async fn autosum_formula(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<String> {
    read(&state, |wb| wb.autosum_formula(sheet, row, col))
}

#[tauri::command]
pub async fn find(state: State<'_, AppState>, sheet: u32, query: String, row: i32, col: i32, match_case: bool) -> CmdResult<Option<(i32, i32)>> {
    read(&state, |wb| wb.find(sheet, &query, (row, col), match_case))
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn find_all(
    state: State<'_, AppState>,
    sheet: Option<u32>,
    query: String,
    match_case: bool,
    whole_cell: bool,
    offset: usize,
    limit: usize,
) -> CmdResult<cellx_core::find_all::FindAllPage> {
    read(&state, |wb| wb.find_all(sheet, &query, match_case, whole_cell, offset, limit))
}

// ---------------------------------------------------------------- editing

#[tauri::command]
pub async fn set_cell(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, input: String) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.set_input(sheet, row, col, &input))
}

#[tauri::command]
pub async fn set_rich_text(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, runs: Vec<cellx_core::rich_text::TextRun>) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.set_rich_text(sheet, row, col, runs))
}

#[tauri::command]
pub async fn calculated_column_offer(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<Option<CellRange>> {
    read(&state, |wb| Ok(wb.calculated_column_offer(sheet, row, col)))
}

#[tauri::command]
pub async fn overwrite_calculated_column(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.overwrite_calculated_column(sheet, row, col))
}

#[tauri::command]
pub async fn set_cells(state: State<'_, AppState>, sheet: u32, cells: Vec<(i32, i32, String)>) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.set_inputs(sheet, &cells))
}

#[tauri::command]
pub async fn fill_range(state: State<'_, AppState>, sheet: u32, range: CellRange, input: String) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.fill_range_with(sheet, range, &input))
}

#[tauri::command]
pub async fn clear(state: State<'_, AppState>, sheet: u32, range: CellRange, what: String) -> CmdResult<RecalcStats> {
    edit(&state, |wb| match what.as_str() {
        "formats" => wb.clear_formatting(sheet, range),
        "all" => wb.clear_all(sheet, range),
        _ => wb.clear_contents(sheet, range),
    })
}

#[tauri::command]
pub async fn copy(state: State<'_, AppState>, sheet: u32, range: CellRange, cut: bool) -> CmdResult<String> {
    read(&state, |wb| wb.copy(sheet, range, cut))
}

#[tauri::command]
pub async fn clear_clipboard(state: State<'_, AppState>) -> CmdResult<()> {
    read(&state, |wb| {
        wb.clear_clipboard();
        Ok(())
    })
}

#[tauri::command]
pub async fn paste(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, text: String, internal: bool) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.paste_with(sheet, row, col, &text, internal))
}

#[tauri::command]
pub async fn auto_fill(state: State<'_, AppState>, sheet: u32, source: CellRange, target: CellRange) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.auto_fill(sheet, source, target))
}

#[tauri::command]
pub async fn copy_fill(state: State<'_, AppState>, sheet: u32, source: CellRange, target: CellRange) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.copy_fill(sheet, source, target))
}

/// 사용자 지정 목록: the user's lists as the app keeps them, applied to every workbook.
#[tauri::command]
pub async fn set_custom_lists(lists: Vec<Vec<String>>) -> CmdResult<cellx_core::custom_lists::CustomLists> {
    Ok(cellx_core::custom_lists::set_user(lists))
}

#[tauri::command]
pub async fn file_custom_lists(state: State<'_, AppState>) -> CmdResult<Vec<Vec<String>>> {
    Ok(lock(&state)?.wb.file_lists().to_vec())
}

#[tauri::command]
pub async fn custom_list_from_range(state: State<'_, AppState>, sheet: u32, range: CellRange) -> CmdResult<Vec<String>> {
    lock(&state)?.wb.custom_list_from_range(sheet, range).map_err(err)
}

#[tauri::command]
pub async fn series_defaults(state: State<'_, AppState>, sheet: u32, range: CellRange) -> CmdResult<cellx_core::fill_series::SeriesDefaults> {
    read(&state, |wb| wb.series_defaults(sheet, range))
}

#[tauri::command]
pub async fn fill_series(state: State<'_, AppState>, sheet: u32, range: CellRange, options: cellx_core::fill_series::SeriesOptions) -> CmdResult<cellx_core::fill_series::SeriesResult> {
    edit(&state, |wb| wb.fill_series(sheet, range, &options))
}

#[tauri::command]
pub async fn analyze(state: State<'_, AppState>, sheet: u32, options: cellx_core::analysis::AnalysisOptions) -> CmdResult<cellx_core::analysis::AnalysisResult> {
    edit(&state, |wb| wb.analyze(sheet, &options))
}

#[tauri::command]
pub async fn consolidate(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, options: cellx_core::consolidate::ConsolidateOptions) -> CmdResult<cellx_core::consolidate::ConsolidateResult> {
    edit(&state, |wb| wb.consolidate(sheet, row, col, &options))
}

#[tauri::command]
pub async fn undo(state: State<'_, AppState>) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.undo())
}

#[tauri::command]
pub async fn redo(state: State<'_, AppState>) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.redo())
}

// ---------------------------------------------------------------- rows and columns

#[tauri::command]
pub async fn insert_rows(state: State<'_, AppState>, sheet: u32, at: i32, count: i32) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.insert_rows(sheet, at, count))
}

#[tauri::command]
pub async fn delete_rows(state: State<'_, AppState>, sheet: u32, at: i32, count: i32) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.delete_rows(sheet, at, count))
}

#[tauri::command]
pub async fn insert_columns(state: State<'_, AppState>, sheet: u32, at: i32, count: i32) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.insert_columns(sheet, at, count))
}

#[tauri::command]
pub async fn delete_columns(state: State<'_, AppState>, sheet: u32, at: i32, count: i32) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.delete_columns(sheet, at, count))
}

#[tauri::command]
pub async fn set_column_width(state: State<'_, AppState>, sheet: u32, c0: i32, c1: i32, px: f64) -> CmdResult<()> {
    edit(&state, |wb| wb.set_column_width(sheet, c0, c1, px))
}

#[tauri::command]
pub async fn set_row_height(state: State<'_, AppState>, sheet: u32, r0: i32, r1: i32, px: f64) -> CmdResult<()> {
    edit(&state, |wb| wb.set_row_height(sheet, r0, r1, px))
}

#[tauri::command]
pub async fn set_hidden(state: State<'_, AppState>, sheet: u32, rows: bool, from: i32, to: i32, hidden: bool) -> CmdResult<()> {
    let axis = if rows { Axis::Row } else { Axis::Column };
    edit(&state, |wb| wb.set_hidden(sheet, axis, from, to, hidden))
}

#[tauri::command]
pub async fn set_show_grid_lines(state: State<'_, AppState>, sheet: u32, show: bool) -> CmdResult<()> {
    edit(&state, |wb| wb.set_show_grid_lines(sheet, show))
}

#[tauri::command]
pub async fn set_frozen(state: State<'_, AppState>, sheet: u32, rows: i32, cols: i32) -> CmdResult<()> {
    edit(&state, |wb| wb.set_frozen(sheet, rows, cols))
}

// ---------------------------------------------------------------- formatting

#[tauri::command]
pub async fn set_style(state: State<'_, AppState>, sheet: u32, range: CellRange, path: String, value: String) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.set_style(sheet, range, &path, &value))
}

#[tauri::command]
pub async fn set_border(
    state: State<'_, AppState>,
    sheet: u32,
    range: CellRange,
    kind: String,
    style: String,
    color: String,
) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.set_border(sheet, range, &kind, &style, &color))
}

#[tauri::command]
pub async fn merge(state: State<'_, AppState>, sheet: u32, range: CellRange, center: bool) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.merge(sheet, range, center))
}

#[tauri::command]
pub async fn unmerge(state: State<'_, AppState>, sheet: u32, range: CellRange) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.unmerge(sheet, range))
}

// ---------------------------------------------------------------- data sheets

#[tauri::command]
pub async fn import_data(
    state: State<'_, AppState>,
    jobs: State<'_, DataJobState>,
    path: String,
    name: String,
    locale: String,
    encoding: Option<String>,
) -> CmdResult<TableInfo> {
    let label = file_label(&path);
    data_jobs::run(&state, &jobs, "import", label, true, |wb| {
        wb.import_data_with_encoding(Path::new(&path), &name, &locale, encoding.as_deref())
    })
}

fn file_label(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

/// Imports several data files into one data sheet.
#[tauri::command]
pub async fn import_combined(
    state: State<'_, AppState>,
    jobs: State<'_, DataJobState>,
    sources: Vec<cellx_core::data::CombineSource>,
    name: String,
    locale: String,
) -> CmdResult<TableInfo> {
    let label = format!("{} files", sources.len());
    data_jobs::run(&state, &jobs, "import", label, true, |wb| wb.import_combined_data(&sources, &name, &locale))
}

/// Imports one worksheet of an Excel or OpenDocument file as a data sheet.
#[tauri::command]
pub async fn import_spreadsheet(
    state: State<'_, AppState>,
    jobs: State<'_, DataJobState>,
    path: String,
    name: String,
    sheet: Option<String>,
    header: bool,
) -> CmdResult<TableInfo> {
    let label = file_label(&path);
    data_jobs::run(&state, &jobs, "import", label, true, |wb| {
        wb.import_spreadsheet_data(Path::new(&path), &name, sheet.as_deref(), header)
    })
}

/// The worksheets of an Excel or OpenDocument file, for the import dialog.
#[tauri::command]
pub async fn spreadsheet_sheets(path: String) -> CmdResult<Vec<String>> {
    cellx_core::data::spreadsheet_sheets(Path::new(&path)).map_err(err)
}

/// The first lines of a data file as the chosen (or detected) encoding reads them.
#[tauri::command]
pub async fn preview_data_file(
    path: String,
    locale: String,
    encoding: Option<String>,
) -> CmdResult<cellx_core::data::FilePreview> {
    cellx_core::data::DataStore::preview_file(Path::new(&path), &locale, encoding.as_deref(), 12).map_err(err)
}

/// The first rows of a user SELECT (SQL editor preview), as a data job so it
/// shows progress and can be cancelled. Makes no data sheet.
#[tauri::command]
pub async fn sql_preview(
    state: State<'_, AppState>,
    jobs: State<'_, DataJobState>,
    sql: String,
) -> CmdResult<cellx_core::data::SqlPreview> {
    data_jobs::run(&state, &jobs, "query", String::new(), false, |wb| wb.preview_sql(&sql, SQL_PREVIEW_ROWS))
}

/// The SQL editor's query plan; `analyze` runs the query to time it.
#[tauri::command]
pub async fn sql_explain(
    state: State<'_, AppState>,
    jobs: State<'_, DataJobState>,
    sql: String,
    analyze: bool,
) -> CmdResult<cellx_core::data::SqlPlan> {
    data_jobs::run(&state, &jobs, "query", String::new(), false, |wb| wb.explain_sql(&sql, analyze))
}

/// The query plan of a data cleaning pipeline (the SQL step editor).
#[tauri::command]
pub async fn sql_explain_step(
    state: State<'_, AppState>,
    jobs: State<'_, DataJobState>,
    pipeline: cellx_core::transform::TransformPipeline,
    analyze: bool,
) -> CmdResult<cellx_core::data::SqlPlan> {
    data_jobs::run(&state, &jobs, "query", String::new(), false, |wb| wb.explain_transform(&pipeline, analyze))
}

/// Rows the SQL editor previews (`docs/design/sql-editor.md` 2).
const SQL_PREVIEW_ROWS: usize = 200;

/// Stores a user SELECT as data sheet `name`; an existing sheet is replaced
/// only with `replace` (`docs/design/sql-editor.md` 4.2).
#[tauri::command]
pub async fn sql_to_table(
    state: State<'_, AppState>,
    jobs: State<'_, DataJobState>,
    sql: String,
    name: String,
    replace: bool,
) -> CmdResult<cellx_core::workbook::SqlRun> {
    let label = name.clone();
    data_jobs::run(&state, &jobs, "query", label, true, |wb| wb.run_sql_to_table(&sql, &name, replace))
}

/// The SQL editor's "save as recipe": a one-step SQL pipeline to save
/// (`docs/design/sql-editor.md` 2). The screen names and saves it.
#[tauri::command]
pub async fn sql_recipe(state: State<'_, AppState>, sql: String) -> CmdResult<cellx_core::transform::TransformPipeline> {
    let mut book = lock(&state)?;
    book.wb.data().sql_recipe_pipeline(&sql).map_err(err)
}

/// DuckDB function names for SQL editor completion.
#[tauri::command]
pub async fn sql_functions(state: State<'_, AppState>) -> CmdResult<Vec<String>> {
    let book = lock(&state)?;
    book.wb.sql_function_names().map_err(err)
}

#[tauri::command]
pub async fn data_page(
    state: State<'_, AppState>,
    jobs: State<'_, DataJobState>,
    table: String,
    offset: u64,
    limit: u64,
    sort: Option<Sort>,
    filters: Vec<ColumnFilter>,
) -> CmdResult<Page> {
    // Registered as a data job: a page deep in a sorted or filtered sheet
    // first saves the row order (seconds on a very large table).
    let label = table.clone();
    data_jobs::run(&state, &jobs, "view", label, false, |wb| {
        wb.data_page(&table, offset, limit.min(5000), sort.as_ref(), &filters)
    })
}

#[tauri::command]
pub async fn data_page_after_rid(
    state: State<'_, AppState>,
    table: String,
    after_rid: Option<i64>,
    limit: u64,
    filters: Vec<ColumnFilter>,
) -> CmdResult<Page> {
    read(&state, |wb| wb.data_page_after_rid(&table, after_rid, limit.min(5000), &filters))
}

#[tauri::command]
pub async fn data_page_after_sort(
    state: State<'_, AppState>,
    table: String,
    cursor: Option<cellx_core::data::SortCursor>,
    limit: u64,
    sort: Sort,
    filters: Vec<ColumnFilter>,
) -> CmdResult<cellx_core::data::KeysetPage> {
    read(&state, |wb| wb.data_page_after_sort(&table, cursor.as_ref(), limit.min(5000), &sort, &filters))
}

#[tauri::command]
pub async fn update_data_cell(state: State<'_, AppState>, table: String, rid: i64, column: String, text: String) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.update_data_cell(&table, rid, &column, &text))
}

#[tauri::command]
pub async fn export_table(
    state: State<'_, AppState>,
    jobs: State<'_, DataJobState>,
    table: String,
    path: String,
    locale: String,
    encoding: Option<String>,
    sort: Option<Sort>,
    filters: Option<Vec<ColumnFilter>>,
) -> CmdResult<()> {
    let _ = locale;
    let label = file_label(&path);
    let filters = filters.unwrap_or_default();
    data_jobs::run(&state, &jobs, "export", label, false, |wb| {
        wb.data().export_view(&table, Path::new(&path), encoding.as_deref(), sort.as_ref(), &filters)
    })
}

#[tauri::command]
pub async fn drop_table(state: State<'_, AppState>, table: String) -> CmdResult<BookInfo> {
    let mut book = lock(&state)?;
    book.wb.drop_table(&table).map_err(err)?;
    book.dirty = true;
    book.edits += 1;
    info(&mut book)
}

// ---------------------------------------------------------------- data model

use cellx_core::model::{Measure, Relationship, RelationshipStatus, RelationshipSuggestion};

#[tauri::command]
pub async fn relationships(state: State<'_, AppState>) -> CmdResult<Vec<RelationshipStatus>> {
    read(&state, |wb| wb.relationship_states())
}

#[tauri::command]
pub async fn suggest_relationships(state: State<'_, AppState>) -> CmdResult<Vec<RelationshipSuggestion>> {
    read(&state, |wb| wb.suggest_relationships())
}

#[tauri::command]
pub async fn add_relationship(
    state: State<'_, AppState>,
    from_table: String,
    from_column: String,
    to_table: String,
    to_column: String,
) -> CmdResult<Relationship> {
    edit(&state, |wb| wb.add_relationship(&from_table, &from_column, &to_table, &to_column))
}

#[tauri::command]
pub async fn delete_relationship(state: State<'_, AppState>, id: u32) -> CmdResult<()> {
    edit(&state, |wb| wb.delete_relationship(id))
}

#[tauri::command]
pub async fn measures(state: State<'_, AppState>) -> CmdResult<Vec<Measure>> {
    read(&state, |wb| Ok(wb.data_model().measures.clone()))
}

#[tauri::command]
pub async fn save_measure(state: State<'_, AppState>, old_name: Option<String>, measure: Measure) -> CmdResult<Measure> {
    edit(&state, |wb| wb.save_measure(old_name.as_deref(), measure))
}

#[tauri::command]
pub async fn delete_measure(state: State<'_, AppState>, name: String) -> CmdResult<()> {
    edit(&state, |wb| wb.delete_measure(&name))
}

/// The value of an expression over all rows, as the measure dialog shows it
/// (empty when blank).
#[tauri::command]
pub async fn measure_preview(state: State<'_, AppState>, expression: String, decimals: Option<u8>) -> CmdResult<String> {
    read(&state, |wb| {
        Ok(match (wb.measure_preview(&expression)?, decimals) {
            (cellx_core::Scalar::Number(n), Some(d)) => cellx_core::dashboard::format_number(n, d),
            (value, _) => value.display(),
        })
    })
}

// ---------------------------------------------------------------- memos, charts, conditional formats, pivots

use cellx_core::extras::{Anchor, Chart, ChartData, ChartKind, PivotDef, PivotSource};
use cellx_core::objects::{CfRuleInput, ConditionalFormattingView, Memo, PasteSpecial};

#[tauri::command]
pub async fn memos(state: State<'_, AppState>, sheet: u32) -> CmdResult<Vec<Memo>> {
    read(&state, |wb| wb.memos(sheet))
}

#[tauri::command]
pub async fn set_memo(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, text: Option<String>) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.set_memo(sheet, row, col, text.as_deref()))
}

#[tauri::command]
pub async fn clear_memos(state: State<'_, AppState>, sheet: u32, range: CellRange) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.clear_memos(sheet, range))
}

#[tauri::command]
pub async fn move_sheet(state: State<'_, AppState>, from: u32, to: u32) -> CmdResult<BookInfo> {
    let mut book = lock(&state)?;
    book.wb.move_sheet(from, to).map_err(err)?;
    book.dirty = true;
    book.edits += 1;
    info(&mut book)
}

#[tauri::command]
pub async fn copy_sheet(state: State<'_, AppState>, sheet: u32, to: u32) -> CmdResult<BookInfo> {
    let mut book = lock(&state)?;
    book.wb.copy_sheet(sheet, to).map_err(err)?;
    book.dirty = true;
    book.edits += 1;
    info(&mut book)
}

#[tauri::command]
pub async fn set_sheet_color(state: State<'_, AppState>, sheet: u32, color: Option<String>) -> CmdResult<BookInfo> {
    let mut book = lock(&state)?;
    book.wb.set_sheet_color(sheet, color).map_err(err)?;
    book.dirty = true;
    book.edits += 1;
    info(&mut book)
}

#[tauri::command]
pub async fn set_sheet_hidden(state: State<'_, AppState>, sheet: u32, hidden: bool) -> CmdResult<BookInfo> {
    let mut book = lock(&state)?;
    book.wb.set_sheet_hidden(sheet, hidden).map_err(err)?;
    book.dirty = true;
    book.edits += 1;
    info(&mut book)
}

#[tauri::command]
pub async fn pictures(state: State<'_, AppState>, sheet: u32) -> CmdResult<Vec<cellx_core::pictures::Picture>> {
    read(&state, |wb| Ok(wb.pictures(sheet)))
}

#[tauri::command]
pub async fn picture_data(state: State<'_, AppState>, id: u32) -> CmdResult<String> {
    read(&state, |wb| wb.picture_data_url(id))
}

#[tauri::command]
pub async fn add_picture_file(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, path: String) -> CmdResult<cellx_core::pictures::Picture> {
    let bytes = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
    edit(&state, |wb| wb.add_picture(sheet, row, col, bytes))
}

#[tauri::command]
pub async fn add_picture_data(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, data: String) -> CmdResult<cellx_core::pictures::Picture> {
    edit(&state, |wb| wb.add_picture_base64(sheet, row, col, &data))
}

/// 그림으로 붙여넣기 and 연결된 그림 (`source`: the sheet and cells it shows).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn add_range_picture(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, data: String, width: f64, height: f64, source: Option<(u32, CellRange)>) -> CmdResult<cellx_core::pictures::Picture> {
    edit(&state, |wb| wb.add_range_picture(sheet, row, col, &data, width, height, source))
}

#[tauri::command]
pub async fn linked_pictures(state: State<'_, AppState>) -> CmdResult<Vec<cellx_core::pictures::Picture>> {
    read(&state, |wb| Ok(wb.linked_pictures()))
}

#[tauri::command]
pub async fn set_picture_snapshot(state: State<'_, AppState>, id: u32, data: String) -> CmdResult<()> {
    // Part of saving, not an edit: the workbook stays unchanged otherwise.
    read(&state, |wb| wb.set_picture_snapshot(id, &data))
}

#[tauri::command]
pub async fn update_picture(state: State<'_, AppState>, id: u32, name: String, anchor: Anchor) -> CmdResult<()> {
    edit(&state, |wb| wb.update_picture(id, name, anchor))
}

#[tauri::command]
pub async fn delete_picture(state: State<'_, AppState>, id: u32) -> CmdResult<()> {
    edit(&state, |wb| wb.delete_picture(id))
}

#[tauri::command]
pub async fn charts(state: State<'_, AppState>, sheet: u32) -> CmdResult<Vec<Chart>> {
    read(&state, |wb| Ok(wb.charts(sheet)))
}

#[tauri::command]
pub async fn add_chart(state: State<'_, AppState>, sheet: u32, kind: ChartKind, range: CellRange) -> CmdResult<Chart> {
    edit(&state, |wb| wb.add_chart(sheet, kind, range))
}

#[tauri::command]
pub async fn update_chart(state: State<'_, AppState>, chart: Chart) -> CmdResult<()> {
    edit(&state, |wb| wb.update_chart(chart))
}

#[tauri::command]
pub async fn delete_chart(state: State<'_, AppState>, id: u32) -> CmdResult<()> {
    edit(&state, |wb| wb.delete_chart(id))
}

#[tauri::command]
pub async fn chart_data(state: State<'_, AppState>, id: u32) -> CmdResult<ChartData> {
    read(&state, |wb| wb.chart_data(id))
}

#[tauri::command]
pub async fn conditional_formats(state: State<'_, AppState>, sheet: u32) -> CmdResult<Vec<ConditionalFormattingView>> {
    read(&state, |wb| wb.conditional_formats(sheet))
}

#[tauri::command]
pub async fn add_conditional_format(state: State<'_, AppState>, sheet: u32, range: CellRange, rule: CfRuleInput) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.add_conditional_format(sheet, range, rule))
}

#[tauri::command]
pub async fn delete_conditional_format(state: State<'_, AppState>, sheet: u32, index: u32) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.delete_conditional_format(sheet, index))
}

#[tauri::command]
pub async fn clear_conditional_formats(state: State<'_, AppState>, sheet: u32, range: Option<CellRange>) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.clear_conditional_formats(sheet, range))
}

#[tauri::command]
pub async fn paste_table(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, table: cellx_core::paste::PasteTable) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.paste_table(sheet, row, col, &table))
}

#[tauri::command]
pub async fn paste_special(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, options: PasteSpecial) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.paste_special(sheet, row, col, options))
}

/// 서식 복사: paints the formats of the source range onto the target.
#[tauri::command]
pub async fn paint_format(state: State<'_, AppState>, source_sheet: u32, source: CellRange, sheet: u32, target: CellRange) -> CmdResult<(CellRange, RecalcStats)> {
    edit(&state, |wb| wb.paint_format(source_sheet, source, sheet, target))
}

#[tauri::command]
pub async fn pivot_fields(state: State<'_, AppState>, source: PivotSource, sheet: u32) -> CmdResult<Vec<String>> {
    read(&state, |wb| wb.pivot_fields(&source, sheet))
}

/// The values a pivot field holds, for the pivot dialog's filter list.
#[tauri::command]
pub async fn pivot_field_values(state: State<'_, AppState>, def: cellx_core::extras::PivotDef, field: String) -> CmdResult<Vec<String>> {
    read(&state, |wb| wb.pivot_field_values(&def, &field))
}

#[tauri::command]
pub async fn pivot_at(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<Option<PivotDef>> {
    read(&state, |wb| Ok(wb.pivot_at(sheet, row, col)))
}

#[tauri::command]
pub async fn save_pivot(state: State<'_, AppState>, def: PivotDef, new_sheet: bool) -> CmdResult<PivotDef> {
    edit(&state, |wb| wb.save_pivot(def, new_sheet))
}

/// The calculated fields of a pivot being edited, checked and tidied up.
#[tauri::command]
pub async fn check_pivot_calculated(state: State<'_, AppState>, def: PivotDef) -> CmdResult<Vec<cellx_core::calcfield::PivotCalcField>> {
    read(&state, |wb| wb.check_pivot_calculated(&def))
}

#[tauri::command]
pub async fn refresh_pivots(state: State<'_, AppState>) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.refresh_pivots())
}

#[tauri::command]
pub async fn delete_pivot(state: State<'_, AppState>, id: u32) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.delete_pivot(id))
}

#[tauri::command]
pub async fn pivot_cell(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<Option<cellx_core::pivot_drill::PivotCell>> {
    read(&state, |wb| Ok(wb.pivot_cell(sheet, row, col)))
}

/// The +/− buttons of the pivot groups on a sheet.
#[tauri::command]
pub async fn pivot_toggles(state: State<'_, AppState>, sheet: u32) -> CmdResult<Vec<cellx_core::pivot_drill::PivotToggle>> {
    read(&state, |wb| Ok(wb.pivot_toggles(sheet)))
}

#[tauri::command]
pub async fn set_pivot_collapsed(state: State<'_, AppState>, id: u32, change: cellx_core::pivot_drill::PivotCollapseChange) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.set_pivot_collapsed(id, change))
}

/// 원본 행 보기: the source rows of a pivot's value cell on a new sheet.
#[tauri::command]
pub async fn drill_pivot(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, as_table: bool) -> CmdResult<cellx_core::pivot_drill::PivotDrill> {
    edit(&state, |wb| wb.drill_pivot(sheet, row, col, as_table))
}

// ---------------------------------------------------------------- dashboards

use cellx_core::dashboard::{Dashboard, ItemView};

/// Every pivot table in the workbook, for the dashboard editor.
#[tauri::command]
pub async fn list_pivots(state: State<'_, AppState>) -> CmdResult<Vec<cellx_core::extras::PivotDef>> {
    read(&state, |wb| Ok(wb.pivots()))
}

#[tauri::command]
pub async fn dashboards(state: State<'_, AppState>) -> CmdResult<Vec<Dashboard>> {
    read(&state, |wb| Ok(wb.dashboards()))
}

#[tauri::command]
pub async fn save_dashboard(state: State<'_, AppState>, dashboard: Dashboard) -> CmdResult<Dashboard> {
    edit(&state, |wb| wb.save_dashboard(dashboard))
}

#[tauri::command]
pub async fn delete_dashboard(state: State<'_, AppState>, id: u32) -> CmdResult<()> {
    edit(&state, |wb| {
        wb.delete_dashboard(id);
        Ok(())
    })
}

#[tauri::command]
pub async fn move_dashboard(state: State<'_, AppState>, id: u32, to: usize) -> CmdResult<()> {
    edit(&state, |wb| wb.move_dashboard(id, to))
}

/// What each item of a dashboard shows now.
#[tauri::command]
pub async fn dashboard_view(state: State<'_, AppState>, id: u32) -> CmdResult<Vec<ItemView>> {
    read(&state, |wb| wb.dashboard_view(id))
}

#[tauri::command]
pub async fn dashboard_filter_columns(state: State<'_, AppState>, id: u32) -> CmdResult<std::collections::BTreeMap<String, cellx_core::data::ColumnKind>> {
    read(&state, |wb| wb.dashboard_filter_columns(id))
}

#[tauri::command]
pub async fn dashboard_filter_values(state: State<'_, AppState>, id: u32, field: String, search: String) -> CmdResult<Vec<String>> {
    read(&state, |wb| wb.dashboard_filter_values(id, &field, &search))
}

/// The data quality rules saved with the project for a data sheet.
#[tauri::command]
pub async fn quality_rules(state: State<'_, AppState>, table: String) -> CmdResult<Vec<cellx_core::quality::QualityRule>> {
    read(&state, |wb| Ok(wb.quality_rules(&table)))
}

#[tauri::command]
pub async fn set_quality_rules(state: State<'_, AppState>, table: String, rules: Vec<cellx_core::quality::QualityRule>) -> CmdResult<()> {
    edit(&state, |wb| {
        wb.set_quality_rules(&table, rules);
        Ok(())
    })
}

// ---------------------------------------------------------------- data tools

use cellx_core::datatools::{
    AutoFilter, ColumnFilter as SheetColumnFilter, DuplicateResult, FilterValue, GoalSeekResult, LinkView, NameView, SortKey, SplitOptions,
    Validation, ValidationFailure,
};

#[tauri::command]
pub async fn sort_range(state: State<'_, AppState>, sheet: u32, range: CellRange, keys: Vec<SortKey>, has_header: bool) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.sort_range(sheet, range, &keys, has_header))
}

#[tauri::command]
pub async fn toggle_auto_filter(state: State<'_, AppState>, sheet: u32, range: CellRange) -> CmdResult<Option<AutoFilter>> {
    edit(&state, |wb| wb.toggle_auto_filter(sheet, range))
}

#[tauri::command]
pub async fn auto_filter(state: State<'_, AppState>, sheet: u32) -> CmdResult<Option<AutoFilter>> {
    read(&state, |wb| Ok(wb.auto_filter(sheet)))
}

#[tauri::command]
pub async fn set_filter_column(state: State<'_, AppState>, sheet: u32, filter: SheetColumnFilter) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.set_filter_column(sheet, filter))
}

#[tauri::command]
pub async fn clear_filters(state: State<'_, AppState>, sheet: u32) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.clear_filters(sheet))
}

#[tauri::command]
pub async fn apply_filter(state: State<'_, AppState>, sheet: u32) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.apply_filter(sheet))
}

#[tauri::command]
pub async fn filter_values(state: State<'_, AppState>, sheet: u32, col: i32) -> CmdResult<Vec<FilterValue>> {
    read(&state, |wb| wb.filter_values(sheet, col))
}

#[tauri::command]
pub async fn filter_colors(state: State<'_, AppState>, sheet: u32, col: i32) -> CmdResult<cellx_core::color_filter::ColumnColors> {
    read(&state, |wb| wb.filter_colors(sheet, col))
}

#[tauri::command]
pub async fn range_colors(
    state: State<'_, AppState>,
    sheet: u32,
    range: CellRange,
    col: i32,
    has_header: bool,
) -> CmdResult<cellx_core::color_filter::ColumnColors> {
    read(&state, |wb| wb.range_colors(sheet, range, col, has_header))
}

#[tauri::command]
pub async fn text_to_columns(state: State<'_, AppState>, sheet: u32, range: CellRange, options: SplitOptions) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.text_to_columns(sheet, range, &options))
}

#[tauri::command]
pub async fn remove_duplicates(state: State<'_, AppState>, sheet: u32, range: CellRange, cols: Vec<i32>, has_header: bool) -> CmdResult<DuplicateResult> {
    edit(&state, |wb| wb.remove_duplicates(sheet, range, &cols, has_header))
}

#[tauri::command]
pub async fn validation_at(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<Option<Validation>> {
    read(&state, |wb| Ok(wb.validation_at(sheet, row, col)))
}

#[tauri::command]
pub async fn set_validation(state: State<'_, AppState>, sheet: u32, range: CellRange, validation: Validation) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.set_validation(sheet, range, validation))
}

#[tauri::command]
pub async fn clear_validation(state: State<'_, AppState>, sheet: u32, range: CellRange) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.clear_validation(sheet, range))
}

#[tauri::command]
pub async fn formula_problem(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, input: String) -> CmdResult<Option<cellx_core::workbook::FormulaProblem>> {
    read(&state, |wb| Ok(wb.formula_problem(sheet, row, col, &input)))
}

/// 함수 인수 창의 미리 보기: 아무것도 바꾸지 않는다.
#[tauri::command]
pub async fn preview_formula(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, expression: String) -> CmdResult<cellx_core::funcargs::FormulaPreview> {
    let mut book = lock(&state)?;
    Ok(book.wb.preview_formula(sheet, row, col, &expression))
}

#[tauri::command]
pub async fn validate_input(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, input: String) -> CmdResult<Option<ValidationFailure>> {
    read(&state, |wb| Ok(wb.validate_input(sheet, row, col, &input)))
}

#[tauri::command]
pub async fn list_items(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<Option<Vec<String>>> {
    read(&state, |wb| Ok(wb.list_items(sheet, row, col)))
}

#[tauri::command]
pub async fn flash_fill(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<(usize, RecalcStats)> {
    edit(&state, |wb| wb.flash_fill(sheet, row, col))
}

#[tauri::command]
pub async fn replace_all(
    state: State<'_, AppState>,
    sheet: Option<u32>,
    find: String,
    replace: String,
    match_case: bool,
    whole_cell: bool,
) -> CmdResult<(usize, RecalcStats)> {
    edit(&state, |wb| wb.replace_all(sheet, &find, &replace, match_case, whole_cell))
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn replace_in_cell(
    state: State<'_, AppState>,
    sheet: u32,
    row: i32,
    col: i32,
    find: String,
    replace: String,
    match_case: bool,
    whole_cell: bool,
) -> CmdResult<bool> {
    edit(&state, |wb| wb.replace_in_cell(sheet, row, col, &find, &replace, match_case, whole_cell))
}

#[tauri::command]
pub async fn names(state: State<'_, AppState>) -> CmdResult<Vec<NameView>> {
    read(&state, |wb| Ok(wb.names()))
}

#[tauri::command]
pub async fn add_name(state: State<'_, AppState>, name: String, scope: Option<u32>, formula: String) -> CmdResult<()> {
    edit(&state, |wb| wb.add_name(&name, scope, &formula))
}

#[tauri::command]
pub async fn update_name(
    state: State<'_, AppState>,
    name: String,
    scope: Option<u32>,
    new_name: String,
    new_scope: Option<u32>,
    formula: String,
) -> CmdResult<()> {
    edit(&state, |wb| wb.update_name(&name, scope, &new_name, new_scope, &formula))
}

#[tauri::command]
pub async fn delete_name(state: State<'_, AppState>, name: String, scope: Option<u32>) -> CmdResult<()> {
    edit(&state, |wb| wb.delete_name(&name, scope))
}

#[tauri::command]
pub async fn link_at(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<Option<LinkView>> {
    read(&state, |wb| wb.link_at(sheet, row, col))
}

#[tauri::command]
pub async fn set_link(
    state: State<'_, AppState>,
    sheet: u32,
    row: i32,
    col: i32,
    target: String,
    internal: bool,
    text: Option<String>,
) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.set_link(sheet, row, col, &target, internal, text.as_deref()))
}

#[tauri::command]
pub async fn delete_link(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.delete_link(sheet, row, col))
}

#[tauri::command]
pub async fn goal_seek(state: State<'_, AppState>, sheet: u32, set_cell: (i32, i32), target: f64, changing: (i32, i32)) -> CmdResult<GoalSeekResult> {
    edit(&state, |wb| wb.goal_seek(sheet, set_cell, target, changing))
}

/// Opens a hyperlink in the default browser or mail app. Only web and mail links:
/// a link in a file must never start a program.
#[tauri::command]
pub async fn open_link(app: tauri::AppHandle, url: String) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let lower = url.trim().to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")) {
        return Err("웹 주소(http, https)와 메일 주소(mailto)만 열 수 있습니다".into());
    }
    app.opener().open_url(url.trim(), None::<&str>).map_err(err)
}

/// Ctrl+P: the system print dialog (PDF is one of its printers).
#[tauri::command]
pub async fn print_page(window: tauri::WebviewWindow) -> CmdResult<()> {
    window.print().map_err(err)
}

/// Writes a picture the screen drew (a dashboard) to the chosen file.
#[tauri::command]
pub async fn save_png(path: String, data: String) -> CmdResult<()> {
    cellx_core::pictures::save_png_base64(Path::new(&path), &data).map_err(err)
}

// ---------------------------------------------------------------- outline, tables, protection, page setup

use cellx_core::outline::{OutlineView, SubtotalOptions};
use cellx_core::sheetopts::{PageSetup, ProtectOptions, ProtectionView, TableUpdate, TableView};

fn axis_of(rows: bool) -> Axis {
    if rows {
        Axis::Row
    } else {
        Axis::Column
    }
}

#[tauri::command]
pub async fn outline(state: State<'_, AppState>, sheet: u32) -> CmdResult<OutlineView> {
    read(&state, |wb| Ok(wb.outline(sheet)))
}

#[tauri::command]
pub async fn group(state: State<'_, AppState>, sheet: u32, rows: bool, from: i32, to: i32) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.group(sheet, axis_of(rows), from, to))
}

#[tauri::command]
pub async fn ungroup(state: State<'_, AppState>, sheet: u32, rows: bool, from: i32, to: i32) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.ungroup(sheet, axis_of(rows), from, to))
}

#[tauri::command]
pub async fn clear_outline(state: State<'_, AppState>, sheet: u32) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.clear_outline(sheet))
}

#[tauri::command]
pub async fn toggle_group(state: State<'_, AppState>, sheet: u32, rows: bool, index: i32, level: u8, collapse: bool) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.toggle_group(sheet, axis_of(rows), index, level, collapse))
}

#[tauri::command]
pub async fn show_outline_level(state: State<'_, AppState>, sheet: u32, rows: bool, level: u8) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.show_outline_level(sheet, axis_of(rows), level))
}

#[tauri::command]
pub async fn subtotal(state: State<'_, AppState>, sheet: u32, range: CellRange, options: SubtotalOptions) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.subtotal(sheet, range, &options))
}

#[tauri::command]
pub async fn remove_subtotals(state: State<'_, AppState>, sheet: u32, range: CellRange) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.remove_subtotals(sheet, range))
}

#[tauri::command]
pub async fn tables_on(state: State<'_, AppState>, sheet: u32) -> CmdResult<Vec<TableView>> {
    read(&state, |wb| Ok(wb.tables_on(sheet)))
}

#[tauri::command]
pub async fn create_table(state: State<'_, AppState>, sheet: u32, range: CellRange, has_header: bool, style: String) -> CmdResult<TableView> {
    edit(&state, |wb| wb.create_table(sheet, range, has_header, &style))
}

#[tauri::command]
pub async fn update_table(state: State<'_, AppState>, update: TableUpdate) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.update_table(&update))
}

#[tauri::command]
pub async fn convert_table_to_range(state: State<'_, AppState>, name: String) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.convert_table_to_range(&name))
}

#[tauri::command]
pub async fn protection(state: State<'_, AppState>, sheet: u32) -> CmdResult<ProtectionView> {
    read(&state, |wb| Ok(wb.protection(sheet)))
}

#[tauri::command]
pub async fn protect_sheet(state: State<'_, AppState>, sheet: u32, password: Option<String>, options: ProtectOptions) -> CmdResult<()> {
    edit(&state, |wb| wb.protect_sheet(sheet, password.as_deref(), options))
}

#[tauri::command]
pub async fn unprotect_sheet(state: State<'_, AppState>, sheet: u32, password: Option<String>) -> CmdResult<()> {
    edit(&state, |wb| wb.unprotect_sheet(sheet, password.as_deref()))
}

#[tauri::command]
pub async fn set_locked(state: State<'_, AppState>, sheet: u32, range: CellRange, locked: bool) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.set_locked(sheet, range, locked))
}

#[tauri::command]
pub async fn page_setup(state: State<'_, AppState>, sheet: u32) -> CmdResult<PageSetup> {
    read(&state, |wb| Ok(wb.page_setup(sheet)))
}

#[tauri::command]
pub async fn set_page_setup(state: State<'_, AppState>, setup: PageSetup) -> CmdResult<()> {
    edit(&state, |wb| wb.set_page_setup(setup))
}

#[tauri::command]
pub async fn page_view(state: State<'_, AppState>, sheet: u32) -> CmdResult<cellx_core::page_view::SheetPageView> {
    read(&state, |wb| Ok(wb.page_view(sheet)))
}

/// 페이지 나누기 미리 보기 is a view: saved with the file, outside undo.
#[tauri::command]
pub async fn set_page_view(state: State<'_, AppState>, sheet: u32, view: cellx_core::page_view::SheetPageView) -> CmdResult<()> {
    let mut book = lock(&state)?;
    if book.wb.set_page_view(sheet, view) {
        book.dirty = true;
        book.edits += 1;
    }
    Ok(())
}

#[tauri::command]
pub async fn insert_page_break(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<()> {
    edit(&state, |wb| wb.insert_page_break(sheet, row, col))
}

#[tauri::command]
pub async fn remove_page_break(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<()> {
    edit(&state, |wb| wb.remove_page_break(sheet, row, col))
}

#[tauri::command]
pub async fn reset_page_breaks(state: State<'_, AppState>, sheet: u32) -> CmdResult<()> {
    edit(&state, |wb| wb.reset_page_breaks(sheet))
}

use cellx_core::audit::{EvalStep, TraceArea};

#[tauri::command]
pub async fn formula_dependency_graph(
    state: State<'_, AppState>,
) -> CmdResult<cellx_core::audit::FormulaDependencyGraph> {
    read(&state, |wb| wb.formula_dependency_graph())
}

#[tauri::command]
pub async fn trace_precedents(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<Vec<TraceArea>> {
    read(&state, |wb| Ok(wb.trace_precedents(sheet, row, col)))
}

#[tauri::command]
pub async fn trace_dependents(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<Vec<TraceArea>> {
    read(&state, |wb| Ok(wb.trace_dependents(sheet, row, col)))
}

#[tauri::command]
pub async fn formula_steps(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<Vec<EvalStep>> {
    read(&state, |wb| wb.formula_steps(sheet, row, col))
}

use cellx_core::error_check::{CellError, ErrorRule, ErrorScan};

#[tauri::command]
pub async fn check_errors(state: State<'_, AppState>, sheet: u32, range: CellRange, rules: Vec<ErrorRule>) -> CmdResult<Vec<CellError>> {
    read(&state, |wb| wb.check_errors(sheet, range, &rules))
}

/// One slice of 오류 검사; the window asks for the next one, or stops.
#[tauri::command]
pub async fn scan_errors(state: State<'_, AppState>, sheet: u32, from_row: i32, rules: Vec<ErrorRule>) -> CmdResult<ErrorScan> {
    read(&state, |wb| wb.scan_errors(sheet, from_row, 20_000, &rules))
}

#[tauri::command]
pub async fn fix_errors(state: State<'_, AppState>, sheet: u32, range: CellRange, rule: ErrorRule, century: u8) -> CmdResult<()> {
    edit(&state, |wb| wb.fix_errors(sheet, range, rule, century).map(|_| ()))
}

#[tauri::command]
pub async fn ignore_errors(state: State<'_, AppState>, sheet: u32, range: CellRange, rules: Vec<ErrorRule>) -> CmdResult<()> {
    edit(&state, |wb| wb.ignore_errors(sheet, range, &rules))
}

#[tauri::command]
pub async fn reset_ignored_errors(state: State<'_, AppState>, sheet: u32) -> CmdResult<()> {
    edit(&state, |wb| wb.reset_ignored_errors(sheet))
}

use cellx_core::shapes::{Shape, ShapeKind};

#[tauri::command]
pub async fn shapes(state: State<'_, AppState>, sheet: u32) -> CmdResult<Vec<Shape>> {
    read(&state, |wb| Ok(wb.shapes(sheet)))
}

#[tauri::command]
pub async fn add_shape(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, kind: ShapeKind) -> CmdResult<Shape> {
    edit(&state, |wb| wb.add_shape(sheet, row, col, kind))
}

#[tauri::command]
pub async fn update_shape(state: State<'_, AppState>, shape: Shape) -> CmdResult<()> {
    edit(&state, |wb| wb.update_shape(shape))
}

#[tauri::command]
pub async fn delete_shape(state: State<'_, AppState>, id: u32) -> CmdResult<()> {
    edit(&state, |wb| wb.delete_shape(id))
}

use cellx_core::slicers::{Slicer, SlicerView};
use cellx_core::sparklines::{SparkKind, SparklineGroup, SparklineView};

#[tauri::command]
pub async fn sparklines(state: State<'_, AppState>, sheet: u32) -> CmdResult<Vec<SparklineView>> {
    read(&state, |wb| Ok(wb.sparklines(sheet)))
}

#[tauri::command]
pub async fn sparkline_groups(state: State<'_, AppState>, sheet: u32) -> CmdResult<Vec<SparklineGroup>> {
    read(&state, |wb| Ok(wb.sparkline_groups(sheet)))
}

#[tauri::command]
pub async fn add_sparklines(state: State<'_, AppState>, sheet: u32, kind: SparkKind, data: String, location: CellRange) -> CmdResult<SparklineGroup> {
    edit(&state, |wb| wb.add_sparklines(sheet, kind, &data, location))
}

#[tauri::command]
pub async fn update_sparkline_group(state: State<'_, AppState>, group: SparklineGroup) -> CmdResult<()> {
    edit(&state, |wb| wb.update_sparkline_group(group))
}

#[tauri::command]
pub async fn delete_sparklines(state: State<'_, AppState>, sheet: u32, range: CellRange) -> CmdResult<()> {
    edit(&state, |wb| wb.delete_sparklines(sheet, range))
}

#[tauri::command]
pub async fn slicers(state: State<'_, AppState>, sheet: u32) -> CmdResult<Vec<SlicerView>> {
    read(&state, |wb| Ok(wb.slicers(sheet)))
}

#[tauri::command]
pub async fn add_slicer(state: State<'_, AppState>, table: String, column: String, sheet: u32) -> CmdResult<Slicer> {
    edit(&state, |wb| wb.add_slicer(&table, &column, sheet))
}

#[tauri::command]
pub async fn add_pivot_slicer(state: State<'_, AppState>, pivot: u32, field: String, sheet: u32) -> CmdResult<Slicer> {
    edit(&state, |wb| wb.add_pivot_slicer(pivot, &field, sheet))
}

#[tauri::command]
pub async fn update_slicer(state: State<'_, AppState>, slicer: Slicer) -> CmdResult<()> {
    edit(&state, |wb| wb.update_slicer(slicer))
}

#[tauri::command]
pub async fn delete_slicer(state: State<'_, AppState>, id: u32) -> CmdResult<()> {
    edit(&state, |wb| wb.delete_slicer(id))
}

#[tauri::command]
pub async fn slicer_select(state: State<'_, AppState>, id: u32, values: Option<Vec<String>>) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.slicer_select(id, values))
}

#[tauri::command]
pub async fn pivot_date_fields(state: State<'_, AppState>, pivot: u32) -> CmdResult<Vec<String>> {
    read(&state, |wb| wb.pivot_date_fields(pivot))
}

#[tauri::command]
pub async fn add_timeline(state: State<'_, AppState>, pivot: u32, field: String, sheet: u32) -> CmdResult<Slicer> {
    edit(&state, |wb| wb.add_timeline(pivot, &field, sheet))
}

#[tauri::command]
pub async fn timeline_select(state: State<'_, AppState>, id: u32, period: Option<(String, String)>) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.timeline_select(id, period))
}

use cellx_core::whatif::Scenario;

#[tauri::command]
pub async fn add_data_table(
    state: State<'_, AppState>,
    sheet: u32,
    range: CellRange,
    row_input: Option<String>,
    col_input: Option<String>,
) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.add_data_table(sheet, range, row_input.as_deref(), col_input.as_deref()))
}

#[tauri::command]
pub async fn delete_data_table(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.delete_data_table(sheet, row, col))
}

#[tauri::command]
pub async fn data_table_at(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<bool> {
    read(&state, |wb| Ok(wb.data_table_at(sheet, row, col).is_some()))
}

#[tauri::command]
pub async fn scenarios(state: State<'_, AppState>, sheet: u32) -> CmdResult<Vec<Scenario>> {
    read(&state, |wb| Ok(wb.scenarios(sheet)))
}

#[tauri::command]
pub async fn set_scenario(state: State<'_, AppState>, scenario: Scenario) -> CmdResult<()> {
    edit(&state, |wb| wb.set_scenario(scenario))
}

#[tauri::command]
pub async fn delete_scenario(state: State<'_, AppState>, sheet: u32, name: String) -> CmdResult<()> {
    edit(&state, |wb| wb.delete_scenario(sheet, &name))
}

#[tauri::command]
pub async fn show_scenario(state: State<'_, AppState>, sheet: u32, name: String) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.show_scenario(sheet, &name))
}

#[tauri::command]
pub async fn scenario_summary(state: State<'_, AppState>, sheet: u32, results: Vec<(i32, i32)>) -> CmdResult<u32> {
    edit(&state, |wb| wb.scenario_summary(sheet, &results))
}

use cellx_core::book::CustomView;

#[tauri::command]
pub async fn set_date1904(state: State<'_, AppState>, on: bool) -> CmdResult<cellx_core::workbook::RecalcStats> {
    edit(&state, |wb| wb.set_date1904(on))
}

/// 반복 계산 켜기/끄기와 최대 반복 횟수·최대 변화 (빠지면 Excel 기본값: 100회, 0.001).
#[tauri::command]
pub async fn set_iteration(
    state: State<'_, AppState>,
    on: bool,
    count: Option<i32>,
    delta: Option<f64>,
) -> CmdResult<cellx_core::workbook::RecalcStats> {
    let default = cellx_core::workbook::Iteration::default();
    let iteration = cellx_core::workbook::Iteration { count: count.unwrap_or(default.count), delta: delta.unwrap_or(default.delta) };
    edit(&state, |wb| wb.set_iteration(on.then_some(iteration)))
}

#[tauri::command]
pub async fn protect_book(state: State<'_, AppState>, password: Option<String>) -> CmdResult<()> {
    edit(&state, |wb| wb.protect_book(password.as_deref()))
}

#[tauri::command]
pub async fn unprotect_book(state: State<'_, AppState>, password: Option<String>) -> CmdResult<()> {
    edit(&state, |wb| wb.unprotect_book(password.as_deref()))
}

#[tauri::command]
pub async fn custom_views(state: State<'_, AppState>) -> CmdResult<Vec<CustomView>> {
    read(&state, |wb| Ok(wb.custom_views()))
}

#[tauri::command]
pub async fn add_custom_view(state: State<'_, AppState>, name: String, active: u32, zoom: Option<u16>) -> CmdResult<CustomView> {
    edit(&state, |wb| wb.add_custom_view_at_zoom(&name, active, zoom))
}

#[tauri::command]
pub async fn delete_custom_view(state: State<'_, AppState>, name: String) -> CmdResult<()> {
    edit(&state, |wb| wb.delete_custom_view(&name))
}

#[tauri::command]
pub async fn show_custom_view(state: State<'_, AppState>, name: String) -> CmdResult<u32> {
    edit(&state, |wb| wb.show_custom_view(&name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_the_book_leaves_no_working_folder() {
        let lock = BookLock::new(Book::new().unwrap());
        let dir = lock.lock().unwrap().wb.data_store().spill_dir().to_path_buf();
        assert!(dir.exists());
        lock.close();
        assert!(!dir.exists(), "{}", dir.display());
        assert!(lock.lock().is_err(), "a closed book is not used again");
    }

    #[test]
    fn export_dialog_lists_what_xlsx_would_drop_and_matches_the_save_guard() {
        let dir = project::new_work_dir().unwrap();
        let mut book = Book::new().unwrap();
        let plain = info(&mut book).unwrap();
        assert!(!plain.needs_project && plain.project_only.is_empty());

        let csv = dir.join("orders.csv");
        std::fs::write(&csv, "id,amount\n1,20\n2,30\n").unwrap();
        book.wb.import_data(&csv, "orders").unwrap();
        book.wb.set_input(0, 1, 1, "=SUM(orders[amount])").unwrap();
        let data = info(&mut book).unwrap();
        assert_eq!(data.project_only, vec!["Data", "Formulas"]);
        assert!(data.needs_project);
        // The flag the UI reads and the list it shows must never disagree.
        assert_eq!(data.needs_project, !data.project_only.is_empty());
    }
}
