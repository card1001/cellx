//! A CellX workbook: the Excel-compatible calculation engine (IronCalc's UserModel,
//! which brings Excel's editing operations) plus the data engine (DuckDB), joined by
//! the formula → SQL bridge.
//!
//! Undo: each sheet edit is one [`Action`]. It records how many steps the action
//! pushed onto IronCalc's own history and the bridge formulas before and after, so
//! undoing restores both. Bridge *results* are written straight into the model
//! (outside IronCalc's history): they are recomputed, never undone.

/// Iterative calculation limits (반복 계산).
pub use ironcalc_base::types::Iteration;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use ironcalc_base::expressions::types::Area;
use ironcalc_base::types::{BorderItem, Color, Comment, HorizontalAlignment, VerticalAlignment};
use ironcalc_base::worksheet::NavigationDirection;
use ironcalc_base::{Model, UserModel};
use serde::{Deserialize, Serialize};

/// See [`Workbook::formula_problem`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FormulaProblem {
    /// Does not parse (`=1+`): "There's a problem with this formula."
    Syntax,
    /// A call with too many arguments; English function name (`FLOOR`).
    TooMany { function: String },
    /// A call with too few arguments.
    TooFew { function: String },
}

use crate::bridge::{self, BridgeValue, CellRef, CellResolver};
use crate::data::{ColumnFilter, DataStore, KeysetPage, Page, Sort, SortCursor, TableInfo};
use crate::error::{CellxError, Result};
use crate::datatools::{AutoFilter, Validation};
use crate::sheetopts::{Guard, PageSetup, SheetProtection};
use crate::extras::{Chart, PivotDef};
use crate::objects::{PasteOp, PasteSpecial, PasteWhat};
use crate::refs::{self, Axis};
use ironcalc_base::CellShift;
use crate::value::{from_ironcalc, Scalar};

pub const LOCALE: &str = "en";
pub const LANGUAGE: &str = "en";
pub const TIMEZONE: &str = "Asia/Seoul";
pub const DEFAULT_FONT: &str = "맑은 고딕";
pub const DEFAULT_FONT_SIZE: f64 = 11.0;

/// Passes of "evaluate → refresh bridge calls" before giving up on convergence.
const MAX_BRIDGE_PASSES: usize = 8;

type Key = (u32, i32, i32);
type BridgeMap = BTreeMap<Key, BridgeCell>;

/// A user SELECT saved as a data sheet (`Workbook::run_sql_to_table`).
#[derive(Debug, Clone, Serialize)]
pub struct SqlRun {
    pub table: TableInfo,
    pub rows: u64,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BridgeCell {
    /// What the user typed, e.g. `=SUMIFS(sales[amount], sales[region], B1)`.
    pub formula: String,
    /// What the calculation engine currently holds, e.g. `=1234`.
    #[serde(skip)]
    pub rewritten: Option<String>,
    #[serde(skip)]
    pub error: Option<String>,
}

impl BridgeCell {
    fn new(formula: String) -> Self {
        BridgeCell { formula, rewritten: None, error: None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellRange {
    pub r0: i32,
    pub c0: i32,
    pub r1: i32,
    pub c1: i32,
}

impl CellRange {
    pub fn normalized(self) -> Self {
        CellRange {
            r0: self.r0.min(self.r1),
            c0: self.c0.min(self.c1),
            r1: self.r0.max(self.r1),
            c1: self.c0.max(self.c1),
        }
    }
    pub(crate) fn area(self, sheet: u32) -> Area {
        let r = self.normalized();
        Area { sheet, row: r.r0, column: r.c0, width: r.c1 - r.c0 + 1, height: r.r1 - r.r0 + 1 }
    }
    pub(crate) fn contains(self, row: i32, col: i32) -> bool {
        let r = self.normalized();
        row >= r.r0 && row <= r.r1 && col >= r.c0 && col <= r.c1
    }
    pub(crate) fn intersects(&self, other: &CellRange) -> bool {
        let (a, b) = (self.normalized(), other.normalized());
        a.r0 <= b.r1 && b.r0 <= a.r1 && a.c0 <= b.c1 && b.c0 <= a.c1
    }
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct BorderView {
    pub style: String,
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct CellStyle {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bold: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub italic: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub underline: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub strike: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valign: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub wrap: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// Font size in points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_top: Option<BorderView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_right: Option<BorderView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_bottom: Option<BorderView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_left: Option<BorderView>,
    /// Conditional formatting data bar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bar: Option<BarView>,
    /// Conditional formatting icon (or rating).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<IconView>,
    #[serde(flatten)]
    pub more: crate::cell_format::StyleExtras,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct BarView {
    /// Filled proportion of the cell width, 0..1.
    pub value: f64,
    /// Where zero sits, 0..1.
    pub axis: f64,
    pub color: String,
    pub negative: String,
    pub gradient: bool,
    pub show_value: bool,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct IconView {
    pub name: String,
    pub color: String,
    pub count: u32,
    pub max: u32,
    pub show_value: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CellView {
    pub row: i32,
    pub col: i32,
    pub text: String,
    /// Numbers and dates are right-aligned in the grid, like Excel.
    pub numeric: bool,
    pub error: bool,
    pub bridge: bool,
    /// The cell holds a hyperlink.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub link: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<CellStyle>,
    /// The number, when the cell shows it in the General format: the grid
    /// fits it to the column width as Excel does (fewer decimals, then
    /// scientific notation) instead of cutting it to 11 characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub general: Option<f64>,
    /// The parts of a text that have their own fonts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runs: Option<Vec<crate::rich_text::RunView>>,
    /// The cell is a checkbox, checked or not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checkbox: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Viewport {
    pub cells: Vec<CellView>,
}

/// Everything the grid needs to lay a sheet out.
#[derive(Debug, Clone, Serialize)]
pub struct SheetLayout {
    pub default_row_height: f64,
    pub default_col_width: f64,
    /// (row, height px) for rows whose height differs from the default.
    pub rows: Vec<(i32, f64)>,
    pub hidden_rows: Vec<i32>,
    /// (first column, last column, width px).
    pub cols: Vec<(i32, i32, f64)>,
    pub hidden_cols: Vec<i32>,
    /// (row, col, height, width) of merged ranges.
    pub merges: Vec<(i32, i32, i32, i32)>,
    pub frozen_rows: i32,
    pub frozen_cols: i32,
    pub show_grid_lines: bool,
    pub last_row: i32,
    pub last_col: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct CellDetail {
    pub input: String,
    pub text: String,
    pub bridge_error: Option<String>,
    pub style: CurrentStyle,
    /// The parts of the text, if they have their own fonts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runs: Option<Vec<crate::rich_text::RunView>>,
    /// The cell's font as a part's font, to start a new part from.
    pub run_font: ironcalc_base::types::DxfFont,
}

/// The style of the active cell, for the ribbon's toggle buttons and boxes.
#[derive(Debug, Clone, Serialize)]
pub struct CurrentStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub font: String,
    pub size: f64,
    pub align: String,
    pub valign: String,
    pub wrap: bool,
    pub num_fmt: String,
    pub merged: bool,
    #[serde(flatten)]
    pub more: crate::cell_format::StyleExtras,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct RecalcStats {
    pub passes: usize,
    pub bridge_calls: usize,
    pub bridge_cache_hits: usize,
    pub calc_ms: f64,
    pub bridge_ms: f64,
    /// Formulas evaluated by an incremental recalculation; `None` for a full one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evaluated: Option<usize>,
    /// The bridge results still changed after the last allowed pass: some
    /// values may be out of date. A warning, not an error, so that the
    /// workbook can still be edited, saved and opened.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub not_converged: bool,
}

/// What Excel's status bar shows for a selection.
#[derive(Debug, Clone, Serialize, Default)]
pub struct SelectionStats {
    pub count: u64,
    pub numeric_count: u64,
    pub sum: f64,
    pub average: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

/// State kept outside IronCalc's history, saved before and after each action.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Side {
    bridges: BridgeMap,
    charts: Vec<Chart>,
    pictures: Vec<crate::pictures::Picture>,
    shapes: Vec<crate::shapes::Shape>,
    sparklines: Vec<crate::sparklines::SparklineGroup>,
    slicers: Vec<crate::slicers::Slicer>,
    data_tables: Vec<crate::whatif::DataTable>,
    scenarios: Vec<crate::whatif::Scenario>,
    solver_models: Vec<crate::solver::SolverModel>,
    watches: Vec<crate::watch::Watch>,
    book_protection: Option<crate::book::BookProtection>,
    custom_views: Vec<crate::book::CustomView>,
    pivots: Vec<PivotDef>,
    comments: Vec<Vec<Comment>>,
    threads: Vec<crate::threads::Thread>,
    persons: Vec<crate::threads::Person>,
    filters: Vec<AutoFilter>,
    validations: Vec<Validation>,
    outline_rows: BTreeMap<(u32, i32), u8>,
    outline_cols: BTreeMap<(u32, i32), u8>,
    protections: Vec<SheetProtection>,
    unlocked: Vec<(u32, CellRange)>,
    ignored_errors: Vec<crate::error_check::IgnoredError>,
    kept: Arc<crate::keep::Kept>,
    page_setups: Vec<PageSetup>,
    tables: Vec<(String, ironcalc_base::types::Table)>,
}

impl Side {
    /// Whether going from `self` to `other` can change what formulas compute:
    /// data engine formulas and tables (structured references). Filters,
    /// outline, comments, charts and the like cannot.
    fn affects_values(&self, other: &Side) -> bool {
        self.bridges != other.bridges || self.tables != other.tables || self.data_tables != other.data_tables
    }
}

#[derive(Debug, Clone)]
struct Action {
    steps: usize,
    before: Side,
    after: Side,
    /// Formula texts the action rewrote outside the undo manager (범위로
    /// 변환): (sheet, shared formula index, before, after).
    formulas: Vec<(usize, usize, String, String)>,
    /// What the document inspector removed outside [`Side`], swapped back and
    /// forth by undo and redo.
    stash: Option<Box<crate::inspect::Stash>>,
}

// Dashboard filters share the edit timeline but do not touch the sheet model.
// Keep just the previous selection so undo cannot revert a rename or card edit.
#[derive(Debug, Clone)]
enum HistoryEntry {
    Sheet(Box<Action>),
    DashboardFilters(u32, Vec<crate::dashboard::DashboardFilter>),
}

pub(crate) struct StoredClipboard {
    pub(crate) clip: ironcalc_base::Clipboard,
    /// Bridge formulas in the copied range, by offset from its top-left cell.
    pub(crate) bridges: Vec<(i32, i32, String)>,
    pub(crate) cut: bool,
}

struct ModelCells<'m, 'a> {
    /// Mutable only to evaluate expression arguments ([`CellResolver::evaluate`]).
    model: std::cell::RefCell<&'m mut Model<'a>>,
    sheet: u32,
    /// The cell of the formula, the context of expression arguments.
    row: i32,
    column: i32,
}

impl CellResolver for ModelCells<'_, '_> {
    fn date1904(&self) -> bool {
        self.model.borrow().workbook.settings.date1904
    }

    fn evaluate(&self, expression: &str) -> Option<Scalar> {
        self.model
            .borrow_mut()
            .evaluate_expression(expression, self.sheet, self.row, self.column)
            .map(from_ironcalc)
    }

    fn cell_value(&self, cell: &CellRef) -> Scalar {
        let model = self.model.borrow();
        let sheet = match &cell.sheet {
            None => Some(self.sheet),
            Some(name) => model
                .workbook
                .get_worksheet_names()
                .iter()
                .position(|n| n.eq_ignore_ascii_case(name))
                .map(|i| i as u32),
        };
        match sheet {
            Some(s) => model
                .get_cell_value_by_index(s, cell.row, cell.column)
                .map(from_ironcalc)
                .unwrap_or(Scalar::Error("#REF!".into())),
            None => Scalar::Error("#REF!".into()),
        }
    }
}

pub struct Workbook {
    pub(crate) um: UserModel<'static>,
    pub(crate) data: DataStore,
    data_path: Option<PathBuf>,
    pub(crate) bridges: BridgeMap,
    cache: HashMap<String, BridgeValue>,
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    /// Formula rewrites of the action under way, for its undo entry.
    pub(crate) pending_formulas: Vec<(usize, usize, String, String)>,
    pub(crate) clipboard: Option<StoredClipboard>,
    /// Several ranges copied together; at most one of the two clipboards is set.
    pub(crate) multi_clipboard: Option<crate::multi_range::MultiClipboard>,
    /// Inside [`Self::as_one_step`]: `begin` and `commit` leave the history alone.
    in_step: bool,
    pub(crate) charts: Vec<Chart>,
    pub(crate) pictures: Vec<crate::pictures::Picture>,
    pub(crate) shapes: Vec<crate::shapes::Shape>,
    pub(crate) sparklines: Vec<crate::sparklines::SparklineGroup>,
    pub(crate) slicers: Vec<crate::slicers::Slicer>,
    /// Buttons of pivot slicers (value, available) by pivot, field and
    /// filters, as of the pivot's last refresh (like Excel's pivot cache).
    pub(crate) pivot_slicer_items: HashMap<String, Vec<(String, bool)>>,
    pub(crate) data_tables: Vec<crate::whatif::DataTable>,
    pub(crate) scenarios: Vec<crate::whatif::Scenario>,
    /// 해 찾기 models, one per sheet (saved in the project as solver.json).
    pub(crate) solver_models: Vec<crate::solver::SolverModel>,
    /// 조사식 (saved in the project as watches.json).
    pub(crate) watches: Vec<crate::watch::Watch>,
    pub(crate) book_protection: Option<crate::book::BookProtection>,
    /// 암호로 암호화: saved files are encrypted with it (see `crypt`).
    pub(crate) password: Option<crate::crypt::Password>,
    /// Names the opened file marked hidden, as (lowercased name, sheet id of a
    /// local one). Written back on save.
    pub(crate) hidden_names: Vec<(String, Option<u32>)>,
    pub(crate) custom_views: Vec<crate::book::CustomView>,
    /// Links to other workbooks, kept from the opened file and written back.
    pub(crate) external_links: Vec<crate::ooxml::ExternalLinkPart>,
    /// Power Query parts of the opened xlsx, put back on save.
    pub(crate) power_query_parts: crate::powerquery::PowerQueryParts,
    pub(crate) threads: Vec<crate::threads::Thread>,
    pub(crate) persons: Vec<crate::threads::Person>,
    pub(crate) thread_sources: crate::threads::ThreadSources,
    pub(crate) pivots: Vec<PivotDef>,
    /// Dashboards (saved in the project as dashboards.json).
    pub(crate) dashboards: Vec<crate::dashboard::Dashboard>,
    /// Data quality rules per data sheet (saved in the project as quality.json).
    pub(crate) quality_rules: BTreeMap<String, Vec<crate::quality::QualityRule>>,
    /// Relationships between data sheets and measures (saved as model.json).
    pub(crate) data_model: crate::model::DataModel,
    /// Bumped whenever `data_model` changes.
    pub(crate) model_version: u64,
    /// One-side key uniqueness, by table version.
    pub(crate) key_cache: crate::model::KeyCache,
    pub(crate) filters: Vec<AutoFilter>,
    /// 사용자 지정 목록 the opened file brought; they go before the app's.
    pub(crate) file_lists: Vec<Vec<String>>,
    /// The lists that ordered each pivot table when it was last built.
    pub(crate) pivot_lists: std::collections::BTreeMap<u32, Vec<Vec<String>>>,
    pub(crate) validations: Vec<Validation>,
    pub(crate) outline_rows: BTreeMap<(u32, i32), u8>,
    pub(crate) outline_cols: BTreeMap<(u32, i32), u8>,
    pub(crate) protections: Vec<SheetProtection>,
    pub(crate) unlocked: Vec<(u32, CellRange)>,
    /// 오류 무시 (xlsx `ignoredErrors`).
    pub(crate) ignored_errors: Vec<crate::error_check::IgnoredError>,
    /// What the opened file said that CellX has no place for, put back on save.
    pub(crate) kept: Arc<crate::keep::Kept>,
    /// What the opened file has that saving it will lose, by name.
    pub(crate) lost: Vec<&'static str>,
    /// 페이지 나누기 미리 보기 of each sheet, by sheet id.
    pub(crate) page_views: std::collections::BTreeMap<u32, crate::page_view::SheetPageView>,
    pub(crate) page_setups: Vec<PageSetup>,
    pub(crate) next_object_id: u32,
    pub last_recalc: RecalcStats,
    /// The model was changed outside its history (`model_mut`): the next
    /// recalculation has to be a full one.
    untracked: bool,
}

fn style_key(s: &str) -> String {
    s.trim().to_ascii_lowercase()
}

impl Workbook {
    /// A new, empty workbook with one sheet and an in-memory data engine.
    pub fn new() -> Result<Self> {
        let um = UserModel::new_empty("Book1", LOCALE, TIMEZONE, LANGUAGE)?;
        Self::from_user_model(um, DataStore::open_in_memory()?, None)
    }

    /// Opens an xlsx file. Cached values from Excel are kept until the first recalculation.
    /// An encrypted file is [`CellxError::PasswordRequired`].
    pub fn open_xlsx(path: &Path) -> Result<Self> {
        Self::open_xlsx_with_password(path, None)
    }

    /// Opens an xlsx file that may be encrypted. The password of an encrypted
    /// one is kept for saving; for a plain file it is ignored.
    pub fn open_xlsx_with_password(path: &Path, password: Option<&str>) -> Result<Self> {
        let bytes = std::fs::read(path)?;
        let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Book1".into());
        match crate::crypt::decrypt(&bytes, password)? {
            Some(package) => {
                // The reader's own message could quote the decrypted file.
                let mut wb = Self::from_xlsx_package(&package, &name)
                    .map_err(|_| CellxError::Xlsx("복호화한 내용을 통합 문서로 읽지 못했습니다".into()))?;
                wb.set_password(password.map(crate::crypt::Password::new))?;
                Ok(wb)
            }
            None => Self::from_xlsx_package(&bytes, &name),
        }
    }

    /// A workbook from the bytes of an (unencrypted) xlsx package.
    pub fn from_xlsx_package(bytes: &[u8], name: &str) -> Result<Self> {
        // A Strict Open XML file is read as the transitional file it maps to.
        let bytes = crate::strict::to_transitional(bytes);
        let (model, sheets) = model_and_sheets(&bytes, name)?;
        let mut wb = Self::from_model(model, DataStore::open_in_memory()?, None)?;
        wb.import_extras_with(&bytes, &sheets);
        Ok(wb)
    }

    pub(crate) fn from_model(model: Model<'static>, data: DataStore, data_path: Option<PathBuf>) -> Result<Self> {
        Self::from_user_model(UserModel::from_model(model), data, data_path)
    }

    fn from_user_model(mut um: UserModel<'static>, data: DataStore, data_path: Option<PathBuf>) -> Result<Self> {
        // CellX decides when to evaluate (it has to refresh bridge results in between).
        um.pause_evaluation();
        // No collaboration: the change queue would only grow and cost a copy of every change.
        um.set_send_queue_enabled(false);
        // Full recalculations share independent formulas out over the cores.
        um.get_model_mut().set_evaluation_threads(calc_threads());
        // Only 자동 고침 links what was typed (see `entry_assist`).
        um.get_model_mut().auto_link = false;
        Ok(Workbook {
            um,
            data,
            data_path,
            bridges: BTreeMap::new(),
            cache: HashMap::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            pending_formulas: Vec::new(),
            clipboard: None,
            multi_clipboard: None,
            in_step: false,
            charts: Vec::new(),
            pictures: Vec::new(),
            shapes: Vec::new(),
            sparklines: Vec::new(),
            slicers: Vec::new(),
            pivot_slicer_items: HashMap::new(),
            data_tables: Vec::new(),
            scenarios: Vec::new(),
            solver_models: Vec::new(),
            watches: Vec::new(),
            ignored_errors: Vec::new(),
            kept: Default::default(),
            lost: Vec::new(),
            book_protection: None,
            password: None,
            hidden_names: Vec::new(),
            custom_views: Vec::new(),
            external_links: Vec::new(),
            power_query_parts: Default::default(),
            pivots: Vec::new(),
            threads: Vec::new(),
            persons: Vec::new(),
            thread_sources: Default::default(),
            dashboards: Vec::new(),
            quality_rules: BTreeMap::new(),
            data_model: crate::model::DataModel::default(),
            model_version: 0,
            key_cache: HashMap::new(),
            filters: Vec::new(),
            file_lists: Vec::new(),
            pivot_lists: Default::default(),
            validations: Vec::new(),
            outline_rows: BTreeMap::new(),
            outline_cols: BTreeMap::new(),
            protections: Vec::new(),
            unlocked: Vec::new(),
            page_setups: Vec::new(),
            page_views: Default::default(),
            next_object_id: 1,
            last_recalc: RecalcStats::default(),
            untracked: true,
        })
    }

    pub(crate) fn set_bridges(&mut self, bridges: BridgeMap) {
        self.bridges = bridges;
    }

    pub(crate) fn bridges(&self) -> &BridgeMap {
        &self.bridges
    }

    /// Threads for full recalculations (1: one thread).
    pub fn set_calc_threads(&mut self, threads: usize) {
        self.um.get_model_mut().set_evaluation_threads(threads);
    }

    /// Share out a full recalculation only when the last one took at least `ms`.
    pub fn set_parallel_threshold_ms(&mut self, ms: f64) {
        self.um.get_model_mut().set_parallel_threshold_ms(ms);
    }

    pub fn model(&self) -> &Model<'_> {
        self.um.get_model()
    }

    pub(crate) fn model_mut(&mut self) -> &mut Model<'static> {
        self.untracked = true;
        self.um.get_model_mut()
    }

    /// The model without marking it changed: for what formulas do not read.
    pub(crate) fn um_model_mut(&mut self) -> &mut Model<'static> {
        self.um.get_model_mut()
    }

    pub fn data_store(&self) -> &DataStore {
        &self.data
    }

    pub fn data(&mut self) -> &mut DataStore {
        &mut self.data
    }

    pub fn data_path(&self) -> Option<&Path> {
        self.data_path.as_deref()
    }

    /// Moves the data engine from memory to a file (needed before saving a project).
    pub fn persist_data_to(&mut self, path: &Path) -> Result<()> {
        if self.data_path.as_deref() == Some(path) {
            return Ok(());
        }
        self.persist_with(path, None)
    }

    /// The same, to a new working folder that goes with the workbook.
    pub(crate) fn persist_data_to_work_dir(&mut self) -> Result<()> {
        let dir = crate::tempdir::WorkDir::new()?;
        let path = dir.path().join("data.duckdb");
        self.persist_with(&path, Some(dir))
    }

    /// Moves the data sheets to a plain working file, or for a protected
    /// workbook to one under a new key; to memory again when there are none.
    pub(crate) fn rehouse_data(&mut self) -> Result<()> {
        if !self.data.table_names()?.is_empty() {
            return self.persist_data_to_work_dir();
        }
        self.data = if self.password.is_some() { DataStore::open_in_memory_protected()? } else { DataStore::open_in_memory()? };
        self.data_path = None;
        self.cache.clear();
        Ok(())
    }

    fn persist_with(&mut self, path: &Path, dir: Option<crate::tempdir::WorkDir>) -> Result<()> {
        let key = match (&self.password, &dir) {
            (Some(_), Some(_)) => Some(crate::duck_secure::FileKey::random()?),
            // A place the caller chose would hold the data as it is.
            (Some(_), None) => return Err(CellxError::Encryption("암호로 보호한 통합 문서의 데이터는 따로 저장할 수 없습니다".into())),
            (None, _) => None,
        };
        self.data.copy_tables_to(path, key.as_ref())?;
        self.data = match (key, dir) {
            (Some(key), Some(dir)) => DataStore::open_encrypted(path, dir, key)?,
            (_, Some(dir)) => DataStore::open_in_work_dir(path, dir)?,
            (_, None) => DataStore::open(path)?,
        };
        self.data_path = Some(path.to_path_buf());
        self.cache.clear();
        Ok(())
    }

    // ------------------------------------------------------------ actions (undo)

    fn side(&self) -> Side {
        Side {
            bridges: self.bridges.clone(),
            charts: self.charts.clone(),
            pictures: self.pictures.clone(),
            shapes: self.shapes.clone(),
            sparklines: self.sparklines.clone(),
            slicers: self.slicers.clone(),
            data_tables: self.data_tables.clone(),
            scenarios: self.scenarios.clone(),
            solver_models: self.solver_models.clone(),
            watches: self.watches.clone(),
            book_protection: self.book_protection.clone(),
            custom_views: self.custom_views.clone(),
            pivots: self.pivots.clone(),
            threads: self.threads.clone(),
            persons: self.persons.clone(),
            comments: self.model().workbook.worksheets.iter().map(|w| w.comments.clone()).collect(),
            filters: self.filters.clone(),
            validations: self.validations.clone(),
            outline_rows: self.outline_rows.clone(),
            outline_cols: self.outline_cols.clone(),
            protections: self.protections.clone(),
            unlocked: self.unlocked.clone(),
            ignored_errors: self.ignored_errors.clone(),
            kept: self.kept.clone(),
            page_setups: self.page_setups.clone(),
            tables: {
                let mut t: Vec<(String, ironcalc_base::types::Table)> =
                    self.model().workbook.tables.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                t.sort_by(|a, b| a.0.cmp(&b.0));
                t
            },
        }
    }

    fn restore_side(&mut self, side: &Side) {
        self.bridges = side.bridges.clone();
        self.charts = side.charts.clone();
        self.pictures = side.pictures.clone();
        self.shapes = side.shapes.clone();
        self.sparklines = side.sparklines.clone();
        self.slicers = side.slicers.clone();
        // Data tables that go take their (untracked) results with them.
        let gone: Vec<CellRange> = self.data_tables.iter().filter(|t| !side.data_tables.iter().any(|x| x.id == t.id)).map(|t| t.results()).collect();
        for (t, r) in self.data_tables.iter().filter(|t| !side.data_tables.iter().any(|x| x.id == t.id)).map(|t| t.sheet).zip(gone) {
            let _ = self.um.get_model_mut().range_clear_contents(&r.area(t));
        }
        self.data_tables = side.data_tables.clone();
        self.scenarios = side.scenarios.clone();
        self.solver_models = side.solver_models.clone();
        self.watches = side.watches.clone();
        self.ignored_errors = side.ignored_errors.clone();
        self.kept = side.kept.clone();
        self.book_protection = side.book_protection.clone();
        self.custom_views = side.custom_views.clone();
        self.pivots = side.pivots.clone();
        self.threads = side.threads.clone();
        self.persons = side.persons.clone();
        self.filters = side.filters.clone();
        self.validations = side.validations.clone();
        self.outline_rows = side.outline_rows.clone();
        self.outline_cols = side.outline_cols.clone();
        self.protections = side.protections.clone();
        self.unlocked = side.unlocked.clone();
        self.page_setups = side.page_setups.clone();
        let tables: HashMap<String, ironcalc_base::types::Table> = side.tables.iter().cloned().collect();
        if self.model().workbook.tables != tables {
            let old = std::mem::replace(&mut self.model_mut().workbook.tables, tables);
            // A table that comes back under another name (undoing a rename):
            // its formulas follow it back.
            let first = |t: &ironcalc_base::types::Table| (t.sheet_name.clone(), t.reference.split(':').next().unwrap_or_default().to_string());
            let now = &self.model().workbook.tables;
            let renames: Vec<(String, String)> = now
                .values()
                .filter(|t| !old.contains_key(&t.name))
                .filter_map(|t| old.values().find(|o| !now.contains_key(&o.name) && first(o) == first(t)).map(|o| (o.name.clone(), t.name.clone())))
                .collect();
            for (from, to) in &renames {
                self.model_mut().restructure(Some((from, to)), None);
            }
            self.model_mut().restructure(None, None);
        }
        // Comments do not change values: no need to mark the model as changed untracked.
        for (ws, c) in self.um.get_model_mut().workbook.worksheets.iter_mut().zip(side.comments.iter()) {
            ws.comments = c.clone();
        }
    }

    pub(crate) fn begin(&self) -> (usize, Side) {
        if self.in_step {
            return (self.um.undo_depth(), Side::default());
        }
        (self.um.undo_depth(), self.side())
    }

    /// Runs several edits as one action: one undo step and one recalculation.
    /// If one of them fails, those before it are taken back.
    pub(crate) fn as_one_step(&mut self, edits: impl FnOnce(&mut Self) -> Result<()>) -> Result<RecalcStats> {
        if self.in_step {
            return edits(self).map(|()| RecalcStats::default());
        }
        let start = self.begin();
        self.in_step = true;
        let result = edits(self);
        self.in_step = false;
        let Err(e) = result else { return self.commit(start) };
        let steps = self.um.undo_depth().saturating_sub(start.0);
        self.pending_formulas.clear();
        if steps > 0 || start.1 != self.side() {
            for _ in 0..steps {
                self.um.undo()?;
            }
            self.restore_side(&start.1);
            // IronCalc's redo steps are now those of the failed edit.
            self.redo.clear();
            self.mark_bridges_dirty();
            self.recalc()?;
        }
        Err(e)
    }

    pub(crate) fn commit(&mut self, start: (usize, Side)) -> Result<RecalcStats> {
        if self.in_step {
            return Ok(RecalcStats::default());
        }
        let steps = self.um.undo_depth().saturating_sub(start.0);
        let after = self.side();
        let changes = if start.1.affects_values(&after) { None } else { self.um.content_changes_since(start.0) };
        let formulas = std::mem::take(&mut self.pending_formulas);
        if steps > 0 || start.1 != after || !formulas.is_empty() {
            self.undo.push(HistoryEntry::Sheet(Box::new(Action { steps, before: start.1, after, formulas, stash: None })));
            self.redo.clear();
        }
        self.recalc_changes(changes)
    }

    /// Like [`Self::commit`], for an action that also changed what `stash`
    /// holds the old values of.
    pub(crate) fn commit_with_stash(&mut self, start: (usize, Side), stash: crate::inspect::Stash) -> Result<RecalcStats> {
        let steps = self.um.undo_depth().saturating_sub(start.0);
        let after = self.side();
        self.pending_formulas.clear();
        self.undo.push(HistoryEntry::Sheet(Box::new(Action { steps, before: start.1, after, formulas: Vec::new(), stash: Some(Box::new(stash)) })));
        self.redo.clear();
        self.untracked = true;
        self.recalc()
    }

    /// Forgets undo and redo: after data was removed that they would need or bring back.
    pub(crate) fn clear_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    /// Takes back what was written since `begin`, for an action that failed part way.
    pub(crate) fn roll_back(&mut self, start: (usize, Side)) {
        // Inside [`Self::as_one_step`] the whole step is taken back there
        // (`begin` returned no side state to restore here).
        if self.in_step {
            return;
        }
        let steps = self.um.undo_depth().saturating_sub(start.0);
        for _ in 0..steps {
            let _ = self.um.undo();
        }
        self.restore_side(&start.1);
        if steps > 0 {
            // The engine dropped its own redo steps at the first write.
            self.redo.clear();
            self.untracked = true;
            self.mark_bridges_dirty();
        }
    }

    pub(crate) fn record_dashboard_filters(&mut self, id: u32, previous: Vec<crate::dashboard::DashboardFilter>) {
        self.undo.push(HistoryEntry::DashboardFilters(id, previous));
        self.redo.clear();
    }

    pub(crate) fn forget_dashboard_filters(&mut self, id: u32) {
        for stack in [&mut self.undo, &mut self.redo] {
            stack.retain(|entry| !matches!(entry, HistoryEntry::DashboardFilters(key, _) if *key == id));
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Filter changes are reversible by swapping selections. Sheet edits
    /// still need IronCalc's direction-specific undo or redo below.
    fn take_sheet_action(&mut self, redo: bool) -> Option<Box<Action>> {
        let (source, target) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        match source.pop()? {
            HistoryEntry::Sheet(a) => Some(a),
            HistoryEntry::DashboardFilters(id, mut filters) => {
                if let Some(d) = self.dashboards.iter_mut().find(|d| d.id == id) {
                    std::mem::swap(&mut d.filters, &mut filters);
                    target.push(HistoryEntry::DashboardFilters(id, filters));
                }
                None
            }
        }
    }

    pub fn undo(&mut self) -> Result<RecalcStats> {
        let Some(mut a) = self.take_sheet_action(false) else { return Ok(RecalcStats::default()) };
        let changes = if a.before.affects_values(&a.after) { None } else { self.um.content_changes_on_top(a.steps, false) };
        for _ in 0..a.steps {
            self.um.undo()?;
        }
        self.restore_side(&a.before);
        if !a.formulas.is_empty() {
            let back: Vec<(usize, usize, &str)> = a.formulas.iter().rev().map(|(s, i, b, _)| (*s, *i, b.as_str())).collect();
            self.model_mut().set_shared_formulas(&back);
        }
        if let Some(stash) = a.stash.as_mut() {
            self.swap_stash(stash);
        }
        self.redo.push(HistoryEntry::Sheet(a));
        self.mark_bridges_dirty();
        self.recalc_changes(changes)
    }

    pub fn redo(&mut self) -> Result<RecalcStats> {
        let Some(mut a) = self.take_sheet_action(true) else { return Ok(RecalcStats::default()) };
        let changes = if a.before.affects_values(&a.after) { None } else { self.um.content_changes_on_top(a.steps, true) };
        for _ in 0..a.steps {
            self.um.redo()?;
        }
        self.restore_side(&a.after);
        if !a.formulas.is_empty() {
            let again: Vec<(usize, usize, &str)> = a.formulas.iter().map(|(s, i, _, t)| (*s, *i, t.as_str())).collect();
            self.model_mut().set_shared_formulas(&again);
        }
        if let Some(stash) = a.stash.as_mut() {
            self.swap_stash(stash);
        }
        self.undo.push(HistoryEntry::Sheet(a));
        self.mark_bridges_dirty();
        self.recalc_changes(changes)
    }

    fn mark_bridges_dirty(&mut self) {
        for b in self.bridges.values_mut() {
            b.rewritten = None;
        }
    }

    // ------------------------------------------------------------ sheets

    pub fn sheet_names(&self) -> Vec<String> {
        self.model().workbook.get_worksheet_names()
    }

    pub fn add_sheet(&mut self) -> Result<u32> {
        self.book_guard()?;
        let start = self.begin();
        self.um.new_sheet()?;
        let index = self.sheet_names().len() as u32 - 1;
        self.commit(start)?;
        Ok(index)
    }

    pub fn rename_sheet(&mut self, sheet: u32, name: &str) -> Result<()> {
        self.book_guard()?;
        let old = self.sheet_names().get(sheet as usize).cloned().unwrap_or_default();
        let start = self.begin();
        self.um.rename_sheet(sheet, name)?;
        // Bridge formulas that name the sheet follow the new name, like Excel formulas do.
        if !old.is_empty() && old != name {
            let quoted_old = quote_sheet(&old);
            let quoted_new = quote_sheet(name);
            for b in self.bridges.values_mut() {
                if b.formula.contains(&format!("{quoted_old}!")) {
                    b.formula = b.formula.replace(&format!("{quoted_old}!"), &format!("{quoted_new}!"));
                    b.rewritten = None;
                }
            }
            self.rename_in_objects(&format!("{quoted_old}!"), &format!("{quoted_new}!"));
            Arc::make_mut(&mut self.kept).rename_sheet(&old, name);
            for t in self.model_mut().workbook.tables.values_mut() {
                if t.sheet_name == old {
                    t.sheet_name = name.to_string();
                }
            }
            self.model_mut().refresh_parser_tables();
        }
        self.commit(start)?;
        Ok(())
    }

    pub fn delete_sheet(&mut self, sheet: u32) -> Result<()> {
        self.book_guard()?;
        if self.sheet_names().len() <= 1 {
            return Err(CellxError::Calc("통합 문서에는 시트가 하나 이상 있어야 합니다".into()));
        }
        let start = self.begin();
        let gone = self.sheet_names().get(sheet as usize).cloned().unwrap_or_default();
        self.model_mut().workbook.tables.retain(|_, t| t.sheet_name != gone);
        self.model_mut().refresh_parser_tables();
        self.um.delete_sheet(sheet)?;
        let old = std::mem::take(&mut self.bridges);
        for ((s, r, c), b) in old {
            if s < sheet {
                self.bridges.insert((s, r, c), b);
            } else if s > sheet {
                self.bridges.insert((s - 1, r, c), b);
            }
        }
        self.break_picture_links(&gone);
        self.objects_after_sheet_delete(sheet);
        Arc::make_mut(&mut self.kept).delete_sheet(sheet, &gone);
        self.outline_after_sheet_delete(sheet);
        if let Some(id) = self.sheet_id(sheet) {
            self.page_views.remove(&id);
        }
        self.sheet_options_after_delete(sheet);
        self.commit(start)?;
        Ok(())
    }

    // ------------------------------------------------------------ cells

    /// What the formula bar shows for a cell.
    pub fn input(&self, sheet: u32, row: i32, col: i32) -> Result<String> {
        if let Some(b) = self.bridges.get(&(sheet, row, col)) {
            return Ok(b.formula.clone());
        }
        Ok(self.um.get_cell_content(sheet, row, col)?)
    }

    pub fn detail(&self, sheet: u32, row: i32, col: i32) -> Result<CellDetail> {
        let s = self.um.get_cell_style(sheet, row, col)?;
        let a = s.alignment.clone().unwrap_or_default();
        let merged = self
            .model()
            .get_merged_cells(sheet)
            .map(|m| m.iter().any(|m| row >= m.row && row < m.row + m.height && col >= m.column && col < m.column + m.width))
            .unwrap_or(false);
        let text = self.model().get_formatted_cell_value(sheet, row, col)?;
        Ok(CellDetail {
            runs: self.runs_view(sheet, row, col, &text),
            run_font: self.base_run_font(sheet, row, col)?,
            input: self.input(sheet, row, col)?,
            text,
            bridge_error: self.bridges.get(&(sheet, row, col)).and_then(|b| b.error.clone()),
            style: CurrentStyle {
                bold: s.font.b,
                italic: s.font.i,
                underline: s.font.u,
                strike: s.font.strike,
                font: s.font.name.clone(),
                size: s.font.sz,
                align: a.horizontal.to_string(),
                valign: a.vertical.to_string(),
                wrap: a.wrap_text,
                num_fmt: s.num_fmt.clone(),
                merged,
                more: crate::cell_format::StyleExtras::of(&s, |c| self.hex(c)),
            },
        })
    }

    pub fn value(&self, sheet: u32, row: i32, col: i32) -> Result<Scalar> {
        Ok(from_ironcalc(self.model().get_cell_value_by_index(sheet, row, col)?))
    }

    fn is_bridge_input(&self, input: &str) -> bool {
        input.starts_with('=') && !bridge::find_calls(input, &|n| self.data.has_table(n)).is_empty()
    }

    /// Why Excel would refuse a typed formula and keep the cell in edit
    /// mode: it does not parse even with its missing closing parentheses
    /// added (`=1+`, `=SUM(1))`), or a function call has too many or too few
    /// arguments (`=FLOOR(1.2,1,2)`). `None` for anything else, including
    /// formulas that call CellX data tables.
    pub fn formula_problem(&self, sheet: u32, row: i32, col: i32, input: &str) -> Option<FormulaProblem> {
        if !input.starts_with('=') || self.is_bridge_input(input) {
            return None;
        }
        use ironcalc_base::arg_count::FormulaProblem as P;
        Some(match self.model().formula_entry_problem(sheet, row, col, input)? {
            P::Syntax => FormulaProblem::Syntax,
            P::ArgCount(p) if p.too_many => FormulaProblem::TooMany { function: p.function },
            P::ArgCount(p) => FormulaProblem::TooFew { function: p.function },
        })
    }

    /// Writes one cell. `record` = through IronCalc's history (user edits) or not.
    pub(crate) fn write_input(&mut self, sheet: u32, row: i32, col: i32, input: &str, record: bool) -> Result<()> {
        self.guard(sheet, CellRange { r0: row, c0: col, r1: row, c1: col }, Guard::Content)?;
        if self.data_table_at(sheet, row, col).is_some() {
            return Err(CellxError::Calc("데이터 표의 일부를 변경할 수 없습니다.".into()));
        }
        let is_bridge = self.is_bridge_input(input);
        let text = if is_bridge {
            self.bridges.insert((sheet, row, col), BridgeCell::new(input.to_string()));
            // Placeholder until the bridge pass fills in the value.
            "=0".to_string()
        } else {
            self.bridges.remove(&(sheet, row, col));
            input.to_string()
        };
        if record {
            self.um.set_user_input(sheet, row, col, &text)?;
            self.fit_after_input(sheet, row, col)?;
        } else {
            self.model_mut().set_user_input(sheet, row, col, text)?;
        }
        Ok(())
    }

    /// Sets a cell from user input (a value or a formula) and recalculates.
    pub fn set_input(&mut self, sheet: u32, row: i32, col: i32, input: &str) -> Result<RecalcStats> {
        if self.input(sheet, row, col)? == input {
            return Ok(RecalcStats::default());
        }
        let start = self.begin();
        self.grow_table_for(sheet, row, col, input);
        self.write_input(sheet, row, col, input, true)?;
        self.fill_calculated_column(sheet, row, col, input);
        self.commit(start)
    }

    /// Sets many cells as one action (typed paste, imports).
    pub fn set_inputs(&mut self, sheet: u32, cells: &[(i32, i32, String)]) -> Result<RecalcStats> {
        let start = self.begin();
        for (row, col, input) in cells {
            self.grow_table_for(sheet, *row, *col, input);
            self.write_input(sheet, *row, *col, input, true)?;
        }
        self.commit(start)
    }

    /// Ctrl+Enter: puts the same entry in every selected cell, moving relative references.
    pub fn fill_range_with(&mut self, sheet: u32, range: CellRange, input: &str) -> Result<RecalcStats> {
        let r = range.normalized();
        let start = self.begin();
        for row in r.r0..=r.r1 {
            for col in r.c0..=r.c1 {
                let text = if input.starts_with('=') {
                    refs::offset_refs(input, row - r.r0, col - r.c0)
                } else {
                    input.to_string()
                };
                self.write_input(sheet, row, col, &text, true)?;
            }
        }
        self.commit(start)
    }

    /// Delete key: clears contents, keeps formatting (checkboxes are unchecked
    /// first and removed by the next press, see `clear_contents_ranges`).
    pub fn clear_contents(&mut self, sheet: u32, range: CellRange) -> Result<RecalcStats> {
        self.clear_contents_ranges(sheet, &[range])
    }

    pub(crate) fn clear_cells(&mut self, sheet: u32, range: CellRange) -> Result<RecalcStats> {
        self.guard(sheet, range, Guard::Content)?;
        // A data table goes only as a whole.
        let r = range.normalized();
        for t in self.data_tables.iter().filter(|t| t.sheet == sheet && t.results().intersects(&r)) {
            let res = t.results();
            if !(r.contains(res.r0, res.c0) && r.contains(res.r1, res.c1)) {
                return Err(CellxError::Calc("데이터 표의 일부를 변경할 수 없습니다.".into()));
            }
        }
        let start = self.begin();
        self.data_tables.retain(|t| !(t.sheet == sheet && r.contains(t.results().r0, t.results().c0) && r.contains(t.results().r1, t.results().c1)));
        self.um.range_clear_contents(&range.area(sheet))?;
        self.bridges.retain(|(s, r, c), _| !(*s == sheet && range.contains(*r, *c)));
        self.commit(start)
    }

    pub fn clear_formatting(&mut self, sheet: u32, range: CellRange) -> Result<RecalcStats> {
        self.guard(sheet, range, Guard::FormatCells)?;
        let start = self.begin();
        self.um.range_clear_formatting(&range.area(sheet))?;
        self.clear_runs(sheet, range)?;
        self.commit(start)
    }

    pub fn clear_all(&mut self, sheet: u32, range: CellRange) -> Result<RecalcStats> {
        self.guard(sheet, range, Guard::Content)?;
        self.guard(sheet, range, Guard::FormatCells)?;
        let start = self.begin();
        self.um.range_clear_all(&range.area(sheet))?;
        self.bridges.retain(|(s, r, c), _| !(*s == sheet && range.contains(*r, *c)));
        self.commit(start)
    }

    // ------------------------------------------------------------ clipboard

    pub(crate) fn select(&mut self, sheet: u32, range: CellRange) -> Result<()> {
        let r = range.normalized();
        self.um.set_selected_sheet(sheet)?;
        self.um.set_selected_cell(r.r0, r.c0)?;
        self.um.set_selected_range(r.r0, r.c0, r.r1, r.c1)?;
        Ok(())
    }

    /// Ctrl+C / Ctrl+X. Returns tab-separated text for the system clipboard.
    pub fn copy(&mut self, sheet: u32, range: CellRange, cut: bool) -> Result<String> {
        let r = range.normalized();
        self.select(sheet, r)?;
        let clip = self.um.copy_to_clipboard()?;
        let bridges = self
            .bridges
            .iter()
            .filter(|((s, row, col), _)| *s == sheet && r.contains(*row, *col))
            .map(|((_, row, col), b)| (row - r.r0, col - r.c0, b.formula.clone()))
            .collect();
        let text = clip.csv().to_string();
        self.clipboard = Some(StoredClipboard { clip, bridges, cut });
        self.multi_clipboard = None;
        Ok(text)
    }

    pub fn clear_clipboard(&mut self) {
        self.clipboard = None;
        self.multi_clipboard = None;
    }

    /// Ctrl+V. If `text` is what CellX itself copied, the cells are pasted with their
    /// formulas, formats and references moved (Excel's paste). Otherwise the text is
    /// entered as values, tab-separated like Excel's clipboard format.
    pub fn paste(&mut self, sheet: u32, at_row: i32, at_col: i32, text: &str) -> Result<RecalcStats> {
        self.paste_with(sheet, at_row, at_col, text, false)
    }

    /// Like [`Self::paste`]; `from_app` = the UI knows the text came from CellX's own copy
    /// (its rendering of the clipboard text may differ from the engine's).
    pub fn paste_with(&mut self, sheet: u32, at_row: i32, at_col: i32, text: &str, from_app: bool) -> Result<RecalcStats> {
        if self.multi_clipboard.is_some() && (from_app || self.is_multi_copy(text)) {
            let all = PasteSpecial { what: PasteWhat::All, op: PasteOp::None, skip_blanks: false, transpose: false };
            return self.paste_multi(sheet, at_row, at_col, all);
        }
        let normalize = |s: &str| s.replace("\r\n", "\n").trim_end_matches('\n').to_string();
        let internal = self
            .clipboard
            .as_ref()
            .is_some_and(|c| from_app || normalize(c.clip.csv()) == normalize(text));
        let start = self.begin();
        if internal {
            let (sr0, sc0, sr1, sc1) = self.clipboard.as_ref().expect("checked above").clip.range();
            let (h, w) = (sr1 - sr0, sc1 - sc0);
            let target = CellRange { r0: at_row, c0: at_col, r1: at_row + h, c1: at_col + w };
            self.guard(sheet, target, Guard::Content)?;
            let stored = self.clipboard.take().expect("checked above");
            self.select(sheet, target)?;
            self.um
                .paste_from_clipboard(stored.clip.sheet(), stored.clip.range(), stored.clip.data(), stored.cut)?;
            if stored.cut {
                let src_sheet = stored.clip.sheet();
                let src = CellRange { r0: sr0, c0: sc0, r1: sr1, c1: sc1 };
                self.comments_cut(src_sheet, src, sheet, at_row, at_col, false);
                self.bridges.retain(|(s, r, c), _| !(*s == src_sheet && src.contains(*r, *c)));
            }
            self.bridges.retain(|(s, r, c), _| !(*s == sheet && target.contains(*r, *c)));
            for (dr, dc, formula) in &stored.bridges {
                let moved = if stored.cut {
                    formula.clone()
                } else {
                    refs::offset_refs(formula, at_row - sr0, at_col - sc0)
                };
                self.bridges.insert((sheet, at_row + dr, at_col + dc), BridgeCell::new(moved));
            }
            if !stored.cut {
                self.clipboard = Some(stored); // a copy can be pasted again; a cut only once
            }
        } else {
            let mut cells = Vec::new();
            for (i, line) in text.replace("\r\n", "\n").trim_end_matches('\n').split('\n').enumerate() {
                for (j, v) in line.split('\t').enumerate() {
                    cells.push((at_row + i as i32, at_col + j as i32, v.to_string()));
                }
            }
            for (row, col, v) in cells {
                self.write_input(sheet, row, col, &v, true)?;
            }
        }
        self.commit(start)
    }

    /// The fill handle: extends `source` to `target` (which contains it), like dragging
    /// the small square at the corner of a selection.
    pub fn auto_fill(&mut self, sheet: u32, source: CellRange, target: CellRange) -> Result<RecalcStats> {
        self.guard(sheet, target, Guard::Content)?;
        let start = self.begin();
        self.auto_fill_cells(sheet, source, target)?;
        self.commit(start)
    }

    /// Ctrl+D / Ctrl+R: like [`Self::auto_fill`], but a single entry of a list
    /// ("월요일") is copied, not continued.
    pub fn copy_fill(&mut self, sheet: u32, source: CellRange, target: CellRange) -> Result<RecalcStats> {
        self.guard(sheet, target, Guard::Content)?;
        let start = self.begin();
        self.fill_cells(sheet, source, target, Vec::new())?;
        self.commit(start)
    }

    /// [`Self::auto_fill`] without its own undo step or protection check.
    pub(crate) fn auto_fill_cells(&mut self, sheet: u32, source: CellRange, target: CellRange) -> Result<()> {
        self.fill_cells(sheet, source, target, self.lists())
    }

    fn fill_cells(&mut self, sheet: u32, source: CellRange, target: CellRange, lists: Vec<Vec<String>>) -> Result<()> {
        self.um.set_fill_lists(lists);
        let s = source.normalized();
        let t = target.normalized();
        let src_area = s.area(sheet);
        let vertical = t.c0 == s.c0 && t.c1 == s.c1;
        if vertical {
            if t.r1 > s.r1 {
                self.um.auto_fill_rows(&src_area, t.r1)?;
            } else if t.r0 < s.r0 {
                self.um.auto_fill_rows(&src_area, t.r0)?;
            }
        } else if t.c1 > s.c1 {
            self.um.auto_fill_columns(&src_area, t.c1)?;
        } else if t.c0 < s.c0 {
            self.um.auto_fill_columns(&src_area, t.c0)?;
        }
        // Bridge formulas repeat the source pattern with moved references.
        let src: Vec<(i32, i32, String)> = self
            .bridges
            .iter()
            .filter(|((sh, r, c), _)| *sh == sheet && s.contains(*r, *c))
            .map(|((_, r, c), b)| (*r, *c, b.formula.clone()))
            .collect();
        self.bridges
            .retain(|(sh, r, c), _| !(*sh == sheet && t.contains(*r, *c) && !s.contains(*r, *c)));
        let (h, w) = (s.r1 - s.r0 + 1, s.c1 - s.c0 + 1);
        for row in t.r0..=t.r1 {
            for col in t.c0..=t.c1 {
                if s.contains(row, col) {
                    continue;
                }
                let sr = s.r0 + (row - s.r0).rem_euclid(h);
                let sc = s.c0 + (col - s.c0).rem_euclid(w);
                if let Some((_, _, f)) = src.iter().find(|(r, c, _)| *r == sr && *c == sc) {
                    let moved = refs::offset_refs(f, row - sr, col - sc);
                    self.bridges.insert((sheet, row, col), BridgeCell::new(moved));
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------ rows and columns

    /// Everything outside the engine follows cells that moved.
    pub(crate) fn shift_all(&mut self, sheet: u32, shift: &CellShift) {
        self.shift_bridges(sheet, shift);
        self.shift_objects(sheet, shift);
        self.shift_outline(sheet, shift);
        self.shift_sheet_options(sheet, shift);
    }

    fn shift_bridges(&mut self, sheet: u32, shift: &CellShift) {
        let names = self.sheet_names();
        let target = names.get(sheet as usize).cloned().unwrap_or_default();
        let old = std::mem::take(&mut self.bridges);
        for ((s, r, c), mut b) in old {
            let own = names.get(s as usize).cloned().unwrap_or_default();
            b.formula = refs::shift_refs(&b.formula, &own, &target, shift);
            b.rewritten = None;
            let to = if s == sheet { shift.cell(r, c) } else { Some((r, c)) };
            if let Some((r, c)) = to {
                self.bridges.insert((s, r, c), b);
            }
        }
    }

    pub fn insert_rows(&mut self, sheet: u32, row: i32, count: i32) -> Result<RecalcStats> {
        self.guard(sheet, CellRange { r0: row, c0: 1, r1: row, c1: 1 }, Guard::InsertRows)?;
        let start = self.begin();
        self.um.insert_rows(sheet, row, count)?;
        self.shift_all(sheet, &Axis::Row.shift(row, count));
        self.commit(start)
    }

    pub fn delete_rows(&mut self, sheet: u32, row: i32, count: i32) -> Result<RecalcStats> {
        self.guard(sheet, CellRange { r0: row, c0: 1, r1: row, c1: 1 }, Guard::DeleteRows)?;
        let start = self.begin();
        let shift = Axis::Row.shift(row, -count);
        self.drop_slicers_of_deleted_tables(sheet, &shift);
        self.um.delete_rows(sheet, row, count)?;
        self.shift_all(sheet, &shift);
        self.commit(start)
    }

    pub fn insert_columns(&mut self, sheet: u32, col: i32, count: i32) -> Result<RecalcStats> {
        self.guard(sheet, CellRange { r0: 1, c0: col, r1: 1, c1: col }, Guard::InsertColumns)?;
        let start = self.begin();
        self.um.insert_columns(sheet, col, count)?;
        self.shift_all(sheet, &Axis::Column.shift(col, count));
        self.commit(start)
    }

    pub fn delete_columns(&mut self, sheet: u32, col: i32, count: i32) -> Result<RecalcStats> {
        self.guard(sheet, CellRange { r0: 1, c0: col, r1: 1, c1: col }, Guard::DeleteColumns)?;
        let start = self.begin();
        let shift = Axis::Column.shift(col, -count);
        self.drop_slicers_of_deleted_tables(sheet, &shift);
        self.um.delete_columns(sheet, col, count)?;
        self.shift_all(sheet, &shift);
        self.commit(start)
    }

    pub fn set_column_width(&mut self, sheet: u32, c0: i32, c1: i32, px: f64) -> Result<()> {
        self.guard(sheet, CellRange { r0: 1, c0, r1: 1, c1 }, Guard::FormatColumns)?;
        let start = self.begin();
        self.um.set_columns_width(sheet, c0.min(c1), c0.max(c1), px)?;
        self.commit(start)?;
        Ok(())
    }

    pub fn set_row_height(&mut self, sheet: u32, r0: i32, r1: i32, px: f64) -> Result<()> {
        self.guard(sheet, CellRange { r0, c0: 1, r1, c1: 1 }, Guard::FormatRows)?;
        let start = self.begin();
        self.um.set_rows_height(sheet, r0.min(r1), r0.max(r1), px)?;
        self.commit(start)?;
        Ok(())
    }

    pub fn set_hidden(&mut self, sheet: u32, axis: Axis, from: i32, to: i32, hidden: bool) -> Result<()> {
        let g = if axis == Axis::Row { Guard::FormatRows } else { Guard::FormatColumns };
        self.guard(sheet, CellRange { r0: from, c0: from, r1: from, c1: from }, g)?;
        let start = self.begin();
        match axis {
            Axis::Row => self.um.set_rows_hidden(sheet, from.min(to), from.max(to), hidden)?,
            Axis::Column => self.um.set_columns_hidden(sheet, from.min(to), from.max(to), hidden)?,
        }
        self.commit(start)?;
        Ok(())
    }

    pub fn set_show_grid_lines(&mut self, sheet: u32, show: bool) -> Result<()> {
        let start = self.begin();
        self.um.set_show_grid_lines(sheet, show)?;
        self.commit(start)?;
        Ok(())
    }

    pub fn set_frozen(&mut self, sheet: u32, rows: i32, cols: i32) -> Result<()> {
        let start = self.begin();
        self.um.set_frozen_rows_count(sheet, rows)?;
        self.um.set_frozen_columns_count(sheet, cols)?;
        self.commit(start)?;
        Ok(())
    }

    // ------------------------------------------------------------ formatting

    /// Applies one style property (`font.b`, `font.name`, `num_fmt`, `fill.fg_color`,
    /// `alignment.horizontal`, …) to a range.
    pub fn set_style(&mut self, sheet: u32, range: CellRange, path: &str, value: &str) -> Result<RecalcStats> {
        self.guard(sheet, range, Guard::FormatCells)?;
        let start = self.begin();
        self.um.update_range_style(&range.area(sheet), path, value)?;
        self.restyle_runs(sheet, range, path, value)?;
        if path == "alignment.text_rotation" {
            self.fit_after_rotation(sheet, range)?;
        }
        self.commit(start)
    }

    /// Sets borders on a range. `kind`: All, Inner, Outer, Top, Right, Bottom, Left,
    /// CenterH, CenterV or None (Excel's border menu). `style`: thin, medium, thick,
    /// double, dotted, …
    pub fn set_border(&mut self, sheet: u32, range: CellRange, kind: &str, style: &str, color: &str) -> Result<RecalcStats> {
        self.guard(sheet, range, Guard::FormatCells)?;
        let spec = serde_json::json!({
            "item": { "style": style, "color": color },
            "type": kind,
        });
        let border: ironcalc_base::BorderArea =
            serde_json::from_value(spec).map_err(|e| CellxError::Calc(format!("테두리 지정이 잘못되었습니다: {e}")))?;
        let start = self.begin();
        self.um.set_area_with_border(&range.area(sheet), &border)?;
        // 테두리 없음 takes the diagonals away too.
        if kind == "None" && self.model().workbook.styles.borders.iter().any(|b| b.diagonal_up || b.diagonal_down) {
            self.um.update_range_style(&range.area(sheet), "border.diagonal_up", "")?;
            self.um.update_range_style(&range.area(sheet), "border.diagonal_down", "")?;
        }
        self.commit(start)
    }

    pub fn merge(&mut self, sheet: u32, range: CellRange, center: bool) -> Result<RecalcStats> {
        self.guard(sheet, range, Guard::FormatCells)?;
        let start = self.begin();
        let area = range.area(sheet);
        if center {
            self.um.merge_cells_center(&area)?;
        } else {
            self.um.merge_cells(&area)?;
        }
        self.commit(start)
    }

    pub fn unmerge(&mut self, sheet: u32, range: CellRange) -> Result<RecalcStats> {
        self.guard(sheet, range, Guard::FormatCells)?;
        let start = self.begin();
        self.um.unmerge_cells(&range.area(sheet))?;
        self.commit(start)
    }

    // ------------------------------------------------------------ navigation and search

    /// Ctrl+Arrow: jumps to the edge of the current data region, like Excel.
    pub fn navigate_edge(&mut self, sheet: u32, row: i32, col: i32, dir: Direction) -> Result<(i32, i32)> {
        self.um.set_selected_sheet(sheet)?;
        self.um.set_selected_cell(row, col)?;
        self.um.on_navigate_to_edge_in_direction(match dir {
            Direction::Up => NavigationDirection::Up,
            Direction::Down => NavigationDirection::Down,
            Direction::Left => NavigationDirection::Left,
            Direction::Right => NavigationDirection::Right,
        })?;
        let v = self.um.get_selected_view();
        Ok((v.row, v.column))
    }

    /// The block of non-empty cells around a cell (Ctrl+A, AutoSum).
    pub fn current_region(&self, sheet: u32, row: i32, col: i32) -> Result<CellRange> {
        let m = self.model();
        let filled = |r: i32, c: i32| r >= 1 && c >= 1 && !m.is_empty_cell(sheet, r, c).unwrap_or(true);
        let mut g = CellRange { r0: row, c0: col, r1: row, c1: col };
        loop {
            let mut grown = false;
            if (g.c0..=g.c1).any(|c| filled(g.r0 - 1, c) || filled(g.r0 - 1, c - 1) || filled(g.r0 - 1, c + 1)) {
                g.r0 -= 1;
                grown = true;
            }
            if (g.c0..=g.c1).any(|c| filled(g.r1 + 1, c) || filled(g.r1 + 1, c - 1) || filled(g.r1 + 1, c + 1)) {
                g.r1 += 1;
                grown = true;
            }
            if (g.r0..=g.r1).any(|r| filled(r, g.c0 - 1)) {
                g.c0 -= 1;
                grown = true;
            }
            if (g.r0..=g.r1).any(|r| filled(r, g.c1 + 1)) {
                g.c1 += 1;
                grown = true;
            }
            if !grown || (g.r1 - g.r0) > 1_000_000 {
                break;
            }
        }
        Ok(g)
    }

    /// Alt+=: the formula Excel's AutoSum would put in `(row, col)`.
    pub fn autosum_formula(&self, sheet: u32, row: i32, col: i32) -> Result<String> {
        let m = self.model();
        let is_num = |r: i32, c: i32| {
            matches!(m.get_cell_value_by_index(sheet, r, c), Ok(ironcalc_base::cell::CellValue::Number(_)))
        };
        let mut r = row - 1;
        while r >= 1 && is_num(r, col) {
            r -= 1;
        }
        if r < row - 1 {
            return Ok(format!("=SUM({}{}:{}{})", refs::column_name(col), r + 1, refs::column_name(col), row - 1));
        }
        let mut c = col - 1;
        while c >= 1 && is_num(row, c) {
            c -= 1;
        }
        if c < col - 1 {
            return Ok(format!("=SUM({}{}:{}{})", refs::column_name(c + 1), row, refs::column_name(col - 1), row));
        }
        Ok("=SUM()".to_string())
    }

    /// Ctrl+F: next cell (row-major, wrapping) whose shown text or formula contains `query`.
    pub fn find(&self, sheet: u32, query: &str, after: (i32, i32), match_case: bool) -> Result<Option<(i32, i32)>> {
        if query.is_empty() {
            return Ok(None);
        }
        let needle = if match_case { query.to_string() } else { query.to_lowercase() };
        let ws = self.model().workbook.worksheet(sheet)?;
        let mut cells: Vec<(i32, i32)> = ws.sheet_data.cells().map(|(r, c, _)| (r, c)).collect();
        cells.sort();
        let matches = |r: i32, c: i32| {
            let shown = self.model().get_formatted_cell_value(sheet, r, c).unwrap_or_default();
            let input = self.input(sheet, r, c).unwrap_or_default();
            let (a, b) = if match_case { (shown, input) } else { (shown.to_lowercase(), input.to_lowercase()) };
            a.contains(&needle) || b.contains(&needle)
        };
        let next = cells.iter().filter(|p| **p > after).chain(cells.iter().filter(|p| **p <= after)).find(|(r, c)| matches(*r, *c));
        Ok(next.copied())
    }

    /// Sum, average and count for the status bar.
    pub fn selection_stats(&self, sheet: u32, range: CellRange) -> Result<SelectionStats> {
        let r = range.normalized();
        let ws = self.model().workbook.worksheet(sheet)?;
        let area = (r.r1 - r.r0 + 1) as i64 * (r.c1 - r.c0 + 1) as i64;
        let positions: Vec<(i32, i32)> = if area > 200_000 {
            ws.sheet_data.cells().map(|(row, col, _)| (row, col)).filter(|(row, col)| r.contains(*row, *col)).collect()
        } else {
            (r.r0..=r.r1).flat_map(|row| (r.c0..=r.c1).map(move |col| (row, col))).collect()
        };
        self.stats_of_cells(sheet, positions)
    }

    pub(crate) fn stats_of_cells(&self, sheet: u32, cells: impl IntoIterator<Item = (i32, i32)>) -> Result<SelectionStats> {
        let mut st = SelectionStats::default();
        for (row, col) in cells {
            match self.model().get_cell_value_by_index(sheet, row, col)? {
                ironcalc_base::cell::CellValue::None => {}
                ironcalc_base::cell::CellValue::Number(n) => {
                    st.count += 1;
                    st.numeric_count += 1;
                    st.sum += n;
                    st.min = Some(st.min.map_or(n, |m: f64| m.min(n)));
                    st.max = Some(st.max.map_or(n, |m: f64| m.max(n)));
                }
                ironcalc_base::cell::CellValue::String(s) if s.is_empty() => {}
                _ => st.count += 1,
            }
        }
        if st.numeric_count > 0 {
            st.average = Some(st.sum / st.numeric_count as f64);
        }
        Ok(st)
    }

    pub fn function_names() -> Vec<String> {
        let mut names = ironcalc_base::supported_function_names();
        names.push("DQUERY".into());
        names.sort();
        names
    }

    // ------------------------------------------------------------ recalculation

    /// Evaluates the workbook, then refreshes every bridge call whose inputs changed,
    /// repeating until no bridge result changes.
    pub fn recalc(&mut self) -> Result<RecalcStats> {
        self.recalc_changes(None)
    }

    /// Recalculates after the content of `changes` was set: only the formulas
    /// that depend on them, or everything (`None`, or after an untracked change).
    pub(crate) fn recalc_changes(&mut self, changes: Option<Vec<(u32, i32, i32)>>) -> Result<RecalcStats> {
        self.sync_pivot_lookups();
        let mut stats = RecalcStats::default();
        let mut changes = if self.untracked { None } else { changes };
        self.untracked = false;
        let mut converged = false;
        for _ in 0..MAX_BRIDGE_PASSES {
            stats.passes += 1;
            let t = Instant::now();
            let model = self.um.get_model_mut();
            match changes.take() {
                Some(cells) => {
                    model.evaluate_changed(&cells);
                    stats.evaluated = match (model.last_partial_evaluation(), stats.evaluated, stats.passes) {
                        (Some(n), Some(before), p) if p > 1 => Some(before + n),
                        (Some(n), _, 1) => Some(n),
                        _ => None,
                    };
                }
                None => {
                    model.invalidate_dependencies();
                    model.evaluate();
                    stats.evaluated = None;
                }
            }
            stats.calc_ms += t.elapsed().as_secs_f64() * 1000.0;

            let t = Instant::now();
            let mut changed = self.refresh_bridges(&mut stats);
            stats.bridge_ms += t.elapsed().as_secs_f64() * 1000.0;
            // 데이터 표 results, worked out against the model as it now is.
            if !self.data_tables.is_empty() {
                changed.extend(self.compute_data_tables());
            }
            if changed.is_empty() {
                converged = true;
                break;
            }
            // Data engine results are written outside the history; the next
            // pass re-evaluates what reads them.
            let mut written = Vec::with_capacity(changed.len());
            for ((sheet, row, col), text) in changed {
                self.um.get_model_mut().set_user_input(sheet, row, col, text)?;
                written.push((sheet, row, col));
            }
            changes = Some(written);
        }
        // The final bridge pass may have set fresh formula text. IronCalc cannot
        // serialize unevaluated cells, even for a recovery copy. Finish that
        // pending evaluation without claiming the bridge itself has converged.
        if let Some(pending) = changes {
            let t = Instant::now();
            let model = self.um.get_model_mut();
            model.evaluate_changed(&pending);
            stats.calc_ms += t.elapsed().as_secs_f64() * 1000.0;
            stats.evaluated = stats.evaluated.zip(model.last_partial_evaluation()).map(|(a, b)| a + b);
        }
        stats.not_converged = !converged;
        self.last_recalc = stats.clone();
        Ok(stats)
    }

    fn refresh_bridges(&mut self, stats: &mut RecalcStats) -> Vec<(Key, String)> {
        let mut changed = Vec::new();
        let keys: Vec<Key> = self.bridges.keys().copied().collect();
        for key in keys {
            let formula = self.bridges[&key].formula.clone();
            let (rewritten, error) = self.rewrite(&formula, key, stats);
            let cell = self.bridges.get_mut(&key).expect("bridge cell exists");
            cell.error = error;
            if cell.rewritten.as_deref() != Some(rewritten.as_str()) {
                cell.rewritten = Some(rewritten.clone());
                changed.push((key, rewritten));
            }
        }
        changed
    }

    // A local grand total for one named measure. Do not ignore unknown
    // members, external connections, filters or tuples and return a wrong total.
    fn cube_measure(&mut self, call: &bridge::BridgeCall) -> Result<Scalar> {
        let text = |i: usize| match call.args.get(i)?.0.as_slice() {
            [bridge::Term::Str(s)] => Some(s.as_str()),
            _ => None,
        };
        let bad = || CellxError::Bridge("ThisWorkbookDataModel: [Measures].[name]".into());
        let member = text(1).ok_or_else(bad)?;
        if !text(0).is_some_and(|c| c.eq_ignore_ascii_case("ThisWorkbookDataModel"))
            || !member.get(..12).is_some_and(|p| p.eq_ignore_ascii_case("[Measures].["))
            || !member.ends_with(']') || member.len() <= 13 {
            return Err(bad());
        }
        let name = self.measure_name(&member[12..member.len() - 1].replace("]]", "]"))?;
        match (call.function.as_str(), call.args.len()) {
            ("CUBEMEMBER", 2) => Ok(Scalar::Text(name)),
            ("CUBEMEMBER", 3) => Ok(Scalar::Text(text(2).ok_or_else(bad)?.into())),
            ("CUBEVALUE", 2) => self.measure_total(&name, &[]),
            _ => Err(bad()),
        }
    }

    /// Replaces every bridge call in `formula` by its current result.
    fn rewrite(&mut self, formula: &str, (sheet, row, column): Key, stats: &mut RecalcStats) -> (String, Option<String>) {
        let mut current = formula.to_string();
        // Evaluate nested data-sheet calls from the inside out.
        for _ in 0..32 {
            let calls = bridge::find_calls(&current, &|n| self.data.has_table(n));
            if calls.is_empty() {
                return (current, None);
            }
            let mut out = String::with_capacity(current.len());
            let mut last = 0;
            for call in calls {
                let result = call.and_then(|call| {
                    if matches!(call.function.as_str(), "CUBEMEMBER" | "CUBEVALUE") {
                        let value = self.cube_measure(&call)?;
                        stats.bridge_calls += 1;
                        return Ok((call.span, BridgeValue::Scalar(value)));
                    }
                    let resolver = ModelCells {
                        model: std::cell::RefCell::new(self.um.get_model_mut()),
                        sheet,
                        row,
                        column,
                    };
                    let mut joins = crate::model::ModelJoins {
                        rels: &self.data_model.relationships,
                        key_cache: &mut self.key_cache,
                    };
                    let compiled = bridge::compile_with_model(&call, &mut self.data, &resolver, &mut joins)?;
                    let versions: Vec<u64> = compiled.tables.iter().map(|t| self.data.version(t)).collect();
                    // Joined calls depend on the relationships too.
                    let key = format!("{}\u{1e}{versions:?}\u{1e}{}", compiled.cache_key(), self.model_version);
                    stats.bridge_calls += 1;
                    let value = match self.cache.get(&key) {
                        Some(v) => {
                            stats.bridge_cache_hits += 1;
                            v.clone()
                        }
                        None => {
                            let v = bridge::execute(&compiled, &self.data)?;
                            if self.cache.len() > 50_000 {
                                self.cache.clear();
                            }
                            self.cache.insert(key, v.clone());
                            v
                        }
                    };
                    Ok((call.span, value))
                });
                match result {
                    Ok((span, value)) => {
                        out.push_str(&current[last..span.0]);
                        out.push_str(&value.to_formula_literal());
                        last = span.1;
                    }
                    Err(e) => return ("=#VALUE!".to_string(), Some(e.to_string())),
                }
            }
            out.push_str(&current[last..]);
            if out == current {
                return ("=#VALUE!".to_string(), Some("중첩 데이터 함수 변환이 진행되지 않았습니다".into()));
            }
            current = out;
        }
        ("=#VALUE!".to_string(), Some("중첩 데이터 함수 깊이가 32단계를 초과했습니다".into()))
    }

    // ------------------------------------------------------------ grid data

    pub fn layout(&self, sheet: u32) -> Result<SheetLayout> {
        let m = self.model();
        let ws = m.workbook.worksheet(sheet)?;
        let default_row_height = m.get_row_height(sheet, refs::LAST_ROW)?;
        let default_col_width = m.get_column_width(sheet, refs::LAST_COL)?;
        let mut rows = Vec::new();
        let mut hidden_rows = Vec::new();
        for r in &ws.rows {
            if r.hidden {
                hidden_rows.push(r.r);
            }
            let h = m.get_row_height(sheet, r.r)?;
            if (h - default_row_height).abs() > 0.01 {
                rows.push((r.r, h));
            }
        }
        let mut cols = Vec::new();
        let mut hidden_cols = Vec::new();
        for c in &ws.cols {
            let w = m.get_column_width(sheet, c.min)?;
            if c.hidden {
                hidden_cols.extend(c.min..=c.max.min(refs::LAST_COL));
            }
            if (w - default_col_width).abs() > 0.01 {
                cols.push((c.min, c.max.min(refs::LAST_COL), w));
            }
        }
        let merges = m
            .get_merged_cells(sheet)?
            .iter()
            .map(|mc| (mc.row, mc.column, mc.height, mc.width))
            .collect();
        let (last_row, last_col) = self.dimensions(sheet)?;
        Ok(SheetLayout {
            default_row_height,
            default_col_width,
            rows,
            hidden_rows,
            cols,
            hidden_cols,
            merges,
            frozen_rows: self.um.get_frozen_rows_count(sheet)?,
            frozen_cols: self.um.get_frozen_columns_count(sheet)?,
            show_grid_lines: self.um.get_show_grid_lines(sheet)?,
            last_row,
            last_col,
        })
    }

    /// A color of the workbook as `#RRGGBB`.
    pub(crate) fn hex(&self, c: &Color) -> Option<String> {
        if *c == Color::None {
            return None;
        }
        let rgb = self.um.resolve_color(c);
        let rgb = rgb.trim_start_matches('#');
        let rgb = if rgb.len() == 8 { &rgb[2..] } else { rgb };
        (!rgb.is_empty()).then(|| format!("#{rgb}"))
    }

    fn cell_style(&self, sheet: u32, row: i32, col: i32, default_font: &(String, f64)) -> Option<CellStyle> {
        let ext = self.um.get_extended_cell_style(sheet, row, col).ok()?;
        let s = &ext.style;
        let color = |c: &Color| self.hex(c);
        let border = |b: &Option<BorderItem>| -> Option<BorderView> {
            b.as_ref().map(|i| BorderView {
                style: crate::cell_format::border_name(&i.style),
                color: color(&i.color).unwrap_or_else(|| "#000000".into()),
            })
        };
        let more = crate::cell_format::StyleExtras::of(s, color);
        let mut cs = CellStyle {
            bold: s.font.b,
            italic: s.font.i,
            underline: s.font.u,
            strike: s.font.strike,
            color: color(&s.font.color).filter(|c| !c.eq_ignore_ascii_case("#000000")),
            fill: more.base_fill().or_else(|| color(&s.fill.color)),
            border_top: border(&s.border.top),
            border_right: border(&s.border.right),
            border_bottom: border(&s.border.bottom),
            border_left: border(&s.border.left),
            more,
            ..Default::default()
        };
        if style_key(&s.font.name) != style_key(&default_font.0) {
            cs.font = Some(s.font.name.clone());
        }
        if s.font.sz != default_font.1 {
            cs.size = Some(s.font.sz);
        }
        if let Some(a) = &s.alignment {
            cs.align = (a.horizontal != HorizontalAlignment::General).then(|| a.horizontal.to_string());
            cs.valign = (a.vertical != VerticalAlignment::Bottom).then(|| a.vertical.to_string());
            cs.wrap = a.wrap_text;
        }
        if let Some(bar) = &ext.data_bar {
            cs.bar = Some(BarView {
                value: bar.value,
                axis: bar.axis_position,
                color: color(&bar.positive_color).unwrap_or_else(|| "#638EC6".into()),
                negative: color(&bar.negative_color).unwrap_or_else(|| "#FF0000".into()),
                gradient: bar.is_gradient,
                show_value: bar.show_value,
            });
        }
        if let Some(icon) = &ext.icon {
            cs.icon = Some(IconView {
                name: format!("{:?}", icon.icon),
                color: color(&icon.color).unwrap_or_else(|| "#000000".into()),
                count: 1,
                max: 1,
                show_value: icon.show_value,
            });
        }
        if let Some(r) = &ext.rating {
            cs.icon = Some(IconView {
                name: format!("{:?}", r.icon),
                color: color(&r.color).unwrap_or_else(|| "#000000".into()),
                count: r.count,
                max: r.max,
                show_value: r.show_value,
            });
        }
        (cs != CellStyle::default()).then_some(cs)
    }

    fn default_font(&self) -> (String, f64) {
        self.model()
            .workbook
            .styles
            .fonts
            .first()
            .map(|f| (f.name.clone(), f.sz))
            .unwrap_or((DEFAULT_FONT.into(), DEFAULT_FONT_SIZE))
    }

    /// Whether the workbook uses the 1904 date system (serial 0 is 1904-01-01).
    pub fn date1904(&self) -> bool {
        self.model().workbook.settings.date1904
    }

    /// Switches the date system. Cell values stay as they are, so the dates
    /// they show move by 1462 days, as in Excel; everything is recalculated.
    pub fn set_date1904(&mut self, on: bool) -> Result<RecalcStats> {
        self.model_mut().workbook.settings.date1904 = on;
        self.untracked = true;
        self.recalc()
    }

    /// Whether circular references are calculated iteratively (Excel's
    /// "Enable iterative calculation"), and with which limits.
    pub fn iteration(&self) -> Option<ironcalc_base::types::Iteration> {
        self.model().workbook.settings.iteration
    }

    /// Turns iterative calculation on (Excel's defaults: 100 iterations,
    /// maximum change 0.001) or off; everything is recalculated. Excel takes
    /// 1 to 32767 iterations and a maximum change that is not negative.
    pub fn set_iteration(&mut self, iteration: Option<ironcalc_base::types::Iteration>) -> Result<RecalcStats> {
        if let Some(i) = iteration {
            if !(1..=32767).contains(&i.count) {
                return Err(CellxError::Calc("최대 반복 횟수는 1에서 32767 사이여야 합니다".into()));
            }
            if !(i.delta.is_finite() && i.delta >= 0.0) {
                return Err(CellxError::Calc("최대 변화는 0 이상의 수여야 합니다".into()));
            }
        }
        self.model_mut().workbook.settings.iteration = iteration;
        self.untracked = true;
        self.recalc()
    }

    pub fn workbook_font(&self) -> (String, f64) {
        let (n, s) = self.default_font();
        (n, s as f64)
    }

    pub fn viewport(&self, sheet: u32, row0: i32, col0: i32, row1: i32, col1: i32) -> Result<Viewport> {
        let ws = self.model().workbook.worksheet(sheet)?;
        let default_font = self.default_font();
        let links = self.um.get_links(sheet)?;
        let tables = self.tables_on(sheet);
        let mut cells = Vec::new();
        let in_table = |row: i32, col: i32| tables.iter().any(|t| t.range.contains(row, col));
        for row in row0..=row1 {
            for col in col0..=col1 {
                let exists = ws.cell(row, col).is_some();
                if !exists && !in_table(row, col) {
                    continue;
                }
                let (text, scalar, mut style) = if exists {
                    (
                        self.model().get_formatted_cell_value(sheet, row, col)?,
                        from_ironcalc(self.model().get_cell_value_by_index(sheet, row, col)?),
                        self.cell_style(sheet, row, col, &default_font),
                    )
                } else {
                    (String::new(), Scalar::Empty, None)
                };
                if in_table(row, col) {
                    let mut cs = style.unwrap_or_default();
                    self.table_style_for(&tables, row, col, &mut cs);
                    style = (cs != CellStyle::default()).then_some(cs);
                }
                if text.is_empty() && style.is_none() {
                    continue;
                }
                let general = match scalar {
                    Scalar::Number(n)
                        if self
                            .model()
                            .num_fmt_of_cell(sheet, row, col)
                            .is_ok_and(|f| f.is_empty() || f.eq_ignore_ascii_case("general")) =>
                    {
                        Some(n)
                    }
                    _ => None,
                };
                let checkbox = match scalar {
                    Scalar::Bool(b) if exists && self.has_checkbox_format(sheet, row, col) => Some(b),
                    _ => None,
                };
                cells.push(CellView {
                    runs: self.runs_view(sheet, row, col, &text),
                    checkbox,
                    row,
                    col,
                    text,
                    general,
                    numeric: matches!(scalar, Scalar::Number(_)),
                    error: matches!(scalar, Scalar::Error(_)),
                    bridge: self.bridges.contains_key(&(sheet, row, col)),
                    link: links.contains_key(&(row, col)),
                    style,
                });
            }
        }
        Ok(Viewport { cells })
    }

    /// Last used row and column of a sheet (Ctrl+End, scroll extents).
    pub fn dimensions(&self, sheet: u32) -> Result<(i32, i32)> {
        let ws = self.model().workbook.worksheet(sheet)?;
        let mut max_row = 0;
        let mut max_col = 0;
        for (row, col, _) in ws.sheet_data.cells() {
            max_row = max_row.max(row);
            max_col = max_col.max(col);
        }
        Ok((max_row, max_col))
    }

    // ------------------------------------------------------------ data sheets

    pub fn import_data(&mut self, path: &Path, table: &str) -> Result<TableInfo> {
        self.import_data_with_locale(path, table, "ko-KR")
    }

    pub fn import_data_with_locale(&mut self, path: &Path, table: &str, locale: &str) -> Result<TableInfo> {
        self.import_data_with_encoding(path, table, locale, None)
    }

    pub fn import_data_with_encoding(&mut self, path: &Path, table: &str, locale: &str, encoding: Option<&str>) -> Result<TableInfo> {
        let info = self.data.import_file_with_encoding(path, table, locale, encoding)?;
        self.reclassify_bridges()?;
        self.recalc()?;
        Ok(info)
    }

    /// Adds the rows of a CSV, TSV or Parquet file to an existing data sheet
    /// (an incremental refresh of a database connection).
    pub fn append_data_with_locale(&mut self, path: &Path, table: &str, locale: &str) -> Result<TableInfo> {
        let info = self.data.append_file(path, table, locale)?;
        self.reclassify_bridges()?;
        self.recalc()?;
        Ok(info)
    }

    /// Imports several files into one data sheet (see [`crate::data::DataStore::import_combined`]).
    pub fn import_combined_data(&mut self, sources: &[crate::data::CombineSource], table: &str, locale: &str) -> Result<TableInfo> {
        let info = self.data.import_combined(sources, table, locale)?;
        self.reclassify_bridges()?;
        self.recalc()?;
        Ok(info)
    }

    /// Imports the files of a folder source (see [`crate::data::DataStore::combine`]).
    pub fn import_checked_combined_data(
        &mut self,
        sources: &[crate::data::CombineSource],
        table: &str,
        locale: &str,
        accept: &dyn Fn(&[(String, String)]) -> bool,
    ) -> Result<(Option<TableInfo>, Vec<(String, String)>)> {
        let (info, schema) = self.data.combine(sources, table, locale, accept)?;
        if info.is_some() {
            self.reclassify_bridges()?;
            self.recalc()?;
        }
        Ok((info, schema))
    }

    /// Imports a worksheet of an xlsx, xlsm, xlsb, xls or ods file as a data sheet.
    pub fn import_spreadsheet_data(
        &mut self,
        path: &Path,
        table: &str,
        sheet: Option<&str>,
        header: bool,
    ) -> Result<TableInfo> {
        let info = self.data.import_spreadsheet(path, table, sheet, header)?;
        self.reclassify_bridges()?;
        self.recalc()?;
        Ok(info)
    }

    /// Keeps the rows of `table` that break `rules` as data sheet `output`.
    pub fn save_quality_failures(&mut self, table: &str, rules: &[crate::quality::QualityRule], output: &str) -> Result<TableInfo> {
        let info = self.data.save_quality_failures(table, rules, output)?;
        self.reclassify_bridges()?;
        self.recalc()?;
        Ok(info)
    }

    /// Runs a user SELECT and stores its result as a data sheet, replacing one
    /// of the same name.
    pub fn create_table_from_query(&mut self, table: &str, sql: &str) -> Result<TableInfo> {
        self.run_sql_to_table(sql, table, true).map(|run| run.table)
    }

    /// The first `limit` rows of a user SELECT (SQL editor preview).
    pub fn preview_sql(&mut self, sql: &str, limit: usize) -> Result<crate::data::SqlPreview> {
        self.data.preview_user_select(sql, limit)
    }

    /// The query plan of a user SELECT (SQL editor).
    pub fn explain_sql(&mut self, sql: &str, analyze: bool) -> Result<crate::data::SqlPlan> {
        self.data.explain_user_select(sql, analyze)
    }

    /// The query plan of a cleaning pipeline (SQL step editor).
    pub fn explain_transform(
        &mut self,
        pipeline: &crate::transform::TransformPipeline,
        analyze: bool,
    ) -> Result<crate::data::SqlPlan> {
        self.data.explain_transform(pipeline, analyze)
    }

    /// Function names for SQL editor completion.
    pub fn sql_function_names(&self) -> Result<Vec<String>> {
        self.data.sql_function_names()
    }

    /// Stores the result of a user SELECT as data sheet `table`
    /// (`docs/design/sql-editor.md` 4.2). The result may not replace a sheet
    /// the query reads, and replaces another existing sheet only with
    /// `replace`. A cancelled run leaves an existing sheet as it was.
    pub fn run_sql_to_table(&mut self, sql: &str, table: &str, replace: bool) -> Result<SqlRun> {
        if !crate::data::is_valid_table_name(table) {
            return Err(CellxError::InvalidName(table.to_string()));
        }
        let (analysis, query, _) = self.data.prepare_user_select(sql)?;
        if let Some(source) = analysis.tables.iter().find(|t| t.eq_ignore_ascii_case(table)) {
            return Err(CellxError::Bridge(format!(
                "쿼리가 읽는 데이터 시트 '{source}'에는 결과를 저장할 수 없습니다. 다른 이름을 쓰세요"
            )));
        }
        let target = match self.data.canonical_table(table) {
            Some(existing) if !replace => {
                return Err(CellxError::Bridge(format!("데이터 시트 '{existing}'가 이미 있습니다")));
            }
            Some(existing) => existing,
            None => table.to_string(),
        };
        let started = Instant::now();
        let info = self.data.create_table_from_sql(&target, &query)?;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        self.reclassify_bridges()?;
        self.recalc()?;
        Ok(SqlRun { rows: info.rows, table: info, elapsed_ms })
    }

    pub fn drop_table(&mut self, table: &str) -> Result<()> {
        self.data.drop_table(table)?;
        self.recalc()?;
        Ok(())
    }

    pub fn tables(&mut self) -> Result<Vec<TableInfo>> {
        let names = self.data.table_names()?;
        names.iter().map(|n| self.data.table_info(n)).collect()
    }

    pub fn data_page(
        &mut self,
        table: &str,
        offset: u64,
        limit: u64,
        sort: Option<&Sort>,
        filters: &[ColumnFilter],
    ) -> Result<Page> {
        self.data.page(table, offset, limit, sort, filters)
    }

    pub fn data_page_after_rid(
        &mut self,
        table: &str,
        after_rid: Option<i64>,
        limit: u64,
        filters: &[ColumnFilter],
    ) -> Result<Page> {
        self.data.page_after_rid(table, after_rid, limit, filters)
    }

    pub fn data_page_after_sort(
        &mut self,
        table: &str,
        cursor: Option<&SortCursor>,
        limit: u64,
        sort: &Sort,
        filters: &[ColumnFilter],
    ) -> Result<KeysetPage> {
        self.data.page_after_sort(table, cursor, limit, sort, filters)
    }

    pub fn update_data_cell(&mut self, table: &str, rid: i64, column: &str, text: &str) -> Result<RecalcStats> {
        self.data.update_cell(table, rid, column, text)?;
        self.recalc()
    }

    /// After a table appears, formulas typed earlier may now be bridge formulas.
    pub(crate) fn reclassify_bridges(&mut self) -> Result<()> {
        let cells: Vec<Key> = self.model().get_all_cells().into_iter().map(|c| (c.index, c.row, c.column)).collect();
        for (sheet, row, col) in cells {
            if self.bridges.contains_key(&(sheet, row, col)) {
                continue;
            }
            let content = self.um.get_cell_content(sheet, row, col)?;
            if content.starts_with('=') && content.contains('[') && self.is_bridge_input(&content) {
                self.write_input(sheet, row, col, &content, false)?;
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------ files

    /// Saves the workbook as xlsx. Bridge formulas are written with their current
    /// results inlined (`=ROUND(1234.5,0)`), so Excel shows the same values.
    pub fn save_xlsx(&self, path: &Path) -> Result<()> {
        let bytes = self.sealed(self.xlsx_bytes()?)?;
        let tmp = path.with_extension("cellx-tmp.xlsx");
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// What the opened file has that neither an xlsx nor a project CellX saves
    /// holds: `macros`, `controls`, `shapes` and so on (see `keep`).
    pub fn lost_on_save(&self) -> &[&'static str] {
        &self.lost
    }

    /// The workbook was saved: what the file had beyond CellX is gone now.
    pub fn saved_without_the_rest(&mut self) {
        self.lost.clear();
    }

    /// The workbook as xlsx bytes, with memos and charts.
    pub fn xlsx_bytes(&self) -> Result<Vec<u8>> {
        let sheets = &self.model().workbook.worksheets;
        let visible: Vec<bool> = sheets.iter().map(|w| w.state == ironcalc_base::types::SheetState::Visible).collect();
        let active = self.kept.active_sheet(&visible);
        let parts = self.sheet_parts();
        // A sheet that gets nothing more gets its kept pieces before it is
        // compressed; the others when the rest is added.
        let finish_sheet = |i: usize, xml: String| match self.kept.sheet(i as u32) {
            Some(kept) if parts.get(i).is_some_and(|p| p.is_empty()) => kept.patch(xml, self.kept.selected(i as u32, active)),
            _ => xml,
        };
        let mut xlsx = std::io::Cursor::new(Vec::new());
        ironcalc::export::save_xlsx_to_writer_with(self.model(), &mut xlsx, Some(active), &finish_sheet).map_err(|e| CellxError::Xlsx(e.to_string()))?;
        let book = crate::ooxml::BookParts {
            protection: self.book_protection_xml(),
            views: self.custom_workbook_views_xml(),
            names: self.custom_view_names_xml(),
            pivot_caches: self.pivot_parts().into_iter().map(|p| (p.cache_id, p.cache)).collect::<std::collections::BTreeMap<_, _>>().into_values().collect(),
            external_links: self.external_links.clone(),
            power_query: self.power_query_parts.clone(),
            persons: self.person_part(),
            color_dxfs: self.color_dxfs(),
            hidden_names: self.hidden_name_parts(),
            kept: self.kept.clone(),
            active,
        };
        let bytes = crate::ooxml::add_extras_with(xlsx.get_ref(), &parts, &self.sheet_names(), &book)?;
        if *self.kept == crate::keep::Kept::default() {
            return Ok(bytes);
        }
        let saved = crate::keep::Saved { theme: &self.model().workbook.theme, visible, used_dxfs: crate::cell_format::dxfs_of_rules(&self.model().workbook) };
        self.kept.finish(bytes, &saved)
    }

    /// Writes the workbook (only `sheets`, when given) as an xlsx file,
    /// encrypted when it has a password.
    pub fn write_xlsx_of_sheets(&self, path: &Path, sheets: Option<&[String]>) -> Result<()> {
        let book = match sheets {
            Some(names) => self.xlsx_bytes_of_sheets(names)?,
            None => self.xlsx_bytes()?,
        };
        Ok(std::fs::write(path, self.sealed(book)?)?)
    }

    /// Saves as xlsx like [`Workbook::save_xlsx`] (only `sheets`, when given)
    /// with every data sheet added as tabs after the sheets: all its rows,
    /// as values, split at 1,048,575 rows (`이름 (2)`, …). Formulas that use
    /// a data sheet are saved with their values, as always. The rows are
    /// streamed from the data store, so memory does not grow with them.
    pub fn save_xlsx_with_data_sheets(&mut self, path: &Path, sheets: Option<&[String]>) -> Result<()> {
        let book = match sheets {
            Some(names) => self.xlsx_bytes_of_sheets(names)?,
            None => self.xlsx_bytes()?,
        };
        let tables = self.data.table_names()?;
        if let (Some(password), false) = (self.password.clone(), tables.is_empty()) {
            return crate::crypt::write_sealed_file(path, &password, true, |out| {
                self.data.write_sealed_xlsx_with_data_sheets(&book, &tables, out)
            });
        }
        let tmp = path.with_extension("cellx-tmp.xlsx");
        let written = if tables.is_empty() {
            std::fs::write(&tmp, self.sealed(book)?).map_err(CellxError::from)
        } else {
            self.data.write_xlsx_with_data_sheets(&book, &tables, &tmp)
        }
        .and_then(|_| std::fs::rename(&tmp, path).map_err(CellxError::from));
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        written
    }

    pub fn bridge_formula_count(&self) -> usize {
        self.bridges.len()
    }

    /// Project definitions that XLSX cannot round-trip. Check data tables separately.
    pub fn has_project_metadata(&self) -> bool {
        !self.bridges.is_empty()
            || !self.dashboards.is_empty()
            || self.pivots.iter().any(|p| !matches!(p.source, crate::extras::PivotSource::Range { .. }))
            || !self.quality_rules.is_empty()
            || !self.data_model.is_empty()
            || !self.solver_models.is_empty()
            || self.has_treemaps()
            || self.has_unwritable_calculated_fields()
    }
}

/// Threads for full recalculations: the cores, at most 8; `CELLX_THREADS` overrides.
pub fn calc_threads() -> usize {
    if let Some(n) = std::env::var("CELLX_THREADS").ok().and_then(|v| v.parse::<usize>().ok()) {
        return n.max(1);
    }
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(8)
}

pub(crate) fn quote_sheet(name: &str) -> String {
    if name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        name.to_string()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

/// The model of a package and, read on another core meanwhile, its worksheets
/// for [`Workbook::import_extras_with`].
pub(crate) fn model_and_sheets(bytes: &[u8], name: &str) -> Result<(Model<'static>, Vec<crate::ooxml::SheetXml>)> {
    std::thread::scope(|s| {
        let sheets = s.spawn(|| crate::ooxml::read_sheets(bytes));
        let model = model_from_xlsx_bytes(bytes, name);
        let sheets = sheets.join().map_err(|_| CellxError::Xlsx("시트 설정을 해석하지 못했습니다".into()));
        Ok((model?, sheets?))
    })
}

pub(crate) fn model_from_xlsx_bytes(bytes: &[u8], name: &str) -> Result<Model<'static>> {
    // A malformed file can trip an assumption deep in the xlsx reader. Report
    // that as a file error instead of letting the panic take the app down.
    if crate::crypt::is_encrypted(bytes) {
        return Err(CellxError::PasswordRequired);
    }
    let loaded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        ironcalc::import::load_from_xlsx_bytes(&crate::sheet_kinds::only_worksheets(bytes), name, LOCALE, TIMEZONE)
            .map_err(|e| CellxError::Xlsx(e.to_string()))
            .and_then(|workbook| Ok(Model::from_workbook(workbook, LANGUAGE)?))
            .map(|mut model| {
                crate::cell_format::fit_rotated_rows(&mut model);
                model
            })
    }));
    loaded.unwrap_or_else(|panic| {
        let detail = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied())
            .unwrap_or("알 수 없는 오류");
        Err(CellxError::Xlsx(format!("파일 구조를 해석하지 못했습니다: {detail}")))
    })
}

pub fn load_xlsx(path: &Path) -> Result<Model<'static>> {
    let bytes = std::fs::read(path)?;
    let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Book1".into());
    if crate::crypt::is_encrypted(&bytes) {
        return Err(CellxError::PasswordRequired);
    }
    let bytes = crate::strict::to_transitional(&bytes);
    let bytes = crate::sheet_kinds::only_worksheets(&bytes);
    let workbook = ironcalc::import::load_from_xlsx_bytes(&bytes, &name, LOCALE, TIMEZONE).map_err(|e| CellxError::Xlsx(e.to_string()))?;
    let mut model = Model::from_workbook(workbook, LANGUAGE)?;
    model.pivot_tables = std::sync::Arc::new(crate::pivotxml::pivot_lookups_from_xlsx(&bytes, &model.workbook.get_worksheet_names()));
    model.external_books = std::sync::Arc::new(crate::ooxml::external_books(&crate::ooxml::read_external_links(&bytes)));
    Ok(model)
}

pub fn save_xlsx(model: &Model, path: &Path) -> Result<()> {
    // IronCalc refuses to overwrite: write next to the target, then replace it.
    let tmp = path.with_extension("cellx-tmp.xlsx");
    if tmp.exists() {
        std::fs::remove_file(&tmp)?;
    }
    let p = tmp
        .to_str()
        .ok_or_else(|| CellxError::Xlsx(format!("경로를 쓸 수 없습니다: {}", path.display())))?;
    ironcalc::export::save_to_xlsx(model, p).map_err(|e| CellxError::Xlsx(e.to_string()))?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_formula_excel_would_refuse_is_reported_before_entry() {
        let wb = Workbook::new().unwrap();
        let many = |f: &str| Some(FormulaProblem::TooMany { function: f.into() });
        let few = |f: &str| Some(FormulaProblem::TooFew { function: f.into() });
        assert_eq!(wb.formula_problem(0, 1, 1, "=FLOOR(1.2,1,2)"), many("FLOOR"));
        assert_eq!(wb.formula_problem(0, 1, 1, "=IF(TRUE,1,ROUND(2))"), few("ROUND"));
        // Closed to =SUM(), which Excel refuses too.
        assert_eq!(wb.formula_problem(0, 1, 1, "=SUM("), few("SUM"));
        for bad in ["=1+", "=1**2", "=SUM(1))"] {
            assert_eq!(wb.formula_problem(0, 1, 1, bad), Some(FormulaProblem::Syntax), "{bad}");
        }
        for ok in ["=FLOOR(1.2,1)", "FLOOR(1,2,3)", "'=ABS(1,2)", "=SUM(1,ABS(2", "3", "1+"] {
            assert_eq!(wb.formula_problem(0, 1, 1, ok), None, "{ok}");
        }
    }

    /// Conditional formatting applied at load reads the values the file was
    /// saved with: Apache POI's StructuredRefs-lots-with-lookups.xlsx (rules
    /// over thousands of VLOOKUPs on a whole column) took six minutes to open.
    #[test]
    fn a_file_with_conditional_formatting_over_lookups_opens_quickly() {
        let path = std::path::Path::new("/tmp/poi/test-data/spreadsheet/StructuredRefs-lots-with-lookups.xlsx");
        if !path.exists() {
            return;
        }
        let start = std::time::Instant::now();
        let mut wb = Workbook::open_xlsx(path).unwrap();
        wb.recalc().unwrap();
        assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
    }


    /// Rewrites one part of an xlsx in memory.
    fn replace_part(xlsx: &[u8], part: &str, edit: impl Fn(String) -> String) -> Vec<u8> {
        use std::io::{Cursor, Read, Write};
        let mut zin = zip::ZipArchive::new(Cursor::new(xlsx)).unwrap();
        let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..zin.len() {
            let mut file = zin.by_index(i).unwrap();
            let name = file.name().unwrap().to_string();
            let mut data = Vec::new();
            file.read_to_end(&mut data).unwrap();
            if name == part {
                data = edit(String::from_utf8(data).unwrap()).into_bytes();
            }
            out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            out.write_all(&data).unwrap();
        }
        out.finish().unwrap().into_inner()
    }

    #[test]
    fn three_d_references_add_up_the_sheets_between_and_keep_their_text() {
        let mut wb = Workbook::new().unwrap();
        let s2 = wb.add_sheet().unwrap();
        let s3 = wb.add_sheet().unwrap();
        wb.rename_sheet(s3, "3월 실적").unwrap();
        let names = wb.sheet_names();
        let (first, last) = (names[0].clone(), names[2].clone());
        wb.set_input(0, 1, 1, "10").unwrap();
        wb.set_input(s2, 1, 1, "20").unwrap();
        wb.set_input(s3, 1, 1, "30").unwrap();
        wb.set_input(s3, 2, 1, "x").unwrap();
        let sum = format!("=SUM('{first}:{last}'!A1)");
        // Unquoted when neither name needs quotes.
        wb.set_input(0, 9, 1, &format!("=SUM({first}:{}!A1)", names[1])).unwrap();
        // Quoted together, as Excel writes a range of sheets when a name needs quotes.
        let quoted = format!("=AVERAGE('{first}:{last}'!A1:A2)");
        wb.set_input(0, 5, 1, &sum).unwrap();
        wb.set_input(0, 6, 1, &quoted).unwrap();
        wb.set_input(0, 7, 1, &format!("=COUNTA('{first}:{last}'!A1:A2)")).unwrap();
        wb.set_input(0, 8, 1, &format!("=VLOOKUP(1,'{first}:{last}'!A1:B2,2,0)")).unwrap();
        wb.recalc().unwrap();
        assert_eq!(wb.value(0, 5, 1).unwrap(), Scalar::Number(60.0));
        assert_eq!(wb.value(0, 6, 1).unwrap(), Scalar::Number(20.0), "text is skipped, as in Excel");
        assert_eq!(wb.value(0, 7, 1).unwrap(), Scalar::Number(4.0));
        assert_eq!(wb.value(0, 9, 1).unwrap(), Scalar::Number(30.0));
        assert_eq!(wb.input(0, 9, 1).unwrap(), format!("=SUM({first}:{}!A1)", names[1]));
        assert!(matches!(wb.value(0, 8, 1).unwrap(), Scalar::Error(_)), "lookups do not take 3-D references");

        // A change on a sheet in between is picked up.
        wb.set_input(s2, 1, 1, "25").unwrap();
        wb.recalc().unwrap();
        assert_eq!(wb.value(0, 5, 1).unwrap(), Scalar::Number(65.0));

        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("three-d.xlsx");
        wb.save_xlsx(&path).unwrap();
        let mut reopened = Workbook::open_xlsx(&path).unwrap();
        reopened.recalc().unwrap();
        assert_eq!(reopened.value(0, 5, 1).unwrap(), Scalar::Number(65.0));
        let text = reopened.input(0, 6, 1).unwrap();
        assert!(text.contains(&format!("'{first}:{last}'!A1:A2")), "{text}");
    }

    #[test]
    fn rows_and_cells_without_a_reference_are_placed_one_after_another() {
        let mut wb = Workbook::new().unwrap();
        wb.set_inputs(0, &[
            (1, 1, "a".into()), (1, 2, "b".into()),
            (2, 1, "1".into()), (2, 2, "2".into()), (2, 3, "=A2+B2".into()),
        ]).unwrap();
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("with-r.xlsx");
        wb.save_xlsx(&path).unwrap();
        // `r` is optional on <row> and <c>; some generators leave it out.
        let strip = |xml: String| {
            let mut out = String::new();
            let mut rest = xml.as_str();
            while let Some(i) = rest.find(" r=\"") {
                let tag_start = rest[..i].rfind('<').unwrap();
                let tag = &rest[tag_start..i];
                let end = i + 4 + rest[i + 4..].find('"').unwrap() + 1;
                out.push_str(&rest[..i]);
                if !(tag.starts_with("<row") || tag.starts_with("<c")) {
                    out.push_str(&rest[i..end]);
                }
                rest = &rest[end..];
            }
            out.push_str(rest);
            out
        };
        let bytes = replace_part(&std::fs::read(&path).unwrap(), "xl/worksheets/sheet1.xml", |xml| {
            assert!(xml.contains("<c r="), "the saved sheet has references to strip");
            let stripped = strip(xml);
            assert!(!stripped.contains("<c r=") && !stripped.contains("<row r="));
            stripped
        });
        let stripped = dir.join("without-r.xlsx");
        std::fs::write(&stripped, bytes).unwrap();
        let mut reopened = Workbook::open_xlsx(&stripped).unwrap();
        reopened.recalc().unwrap();
        assert_eq!(reopened.value(0, 1, 2).unwrap(), crate::Scalar::Text("b".into()));
        assert_eq!(reopened.value(0, 2, 3).unwrap(), crate::Scalar::Number(3.0));
    }

    #[test]
    fn a_stylesheet_without_fonts_or_cell_style_xfs_still_opens() {
        let mut wb = Workbook::new().unwrap();
        wb.set_inputs(0, &[(1, 1, "42".into()), (1, 2, "=A1*2".into())]).unwrap();
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("plain.xlsx");
        wb.save_xlsx(&path).unwrap();
        let cut = |xml: String, tag: &str| {
            let start = xml.find(&format!("<{tag}")).unwrap();
            let end = xml.find(&format!("</{tag}>")).unwrap() + tag.len() + 3;
            format!("{}{}", &xml[..start], &xml[end..])
        };
        let bytes = replace_part(&std::fs::read(&path).unwrap(), "xl/styles.xml", |xml| cut(cut(xml, "fonts"), "cellStyleXfs"));
        let broken = dir.join("no-fonts.xlsx");
        std::fs::write(&broken, bytes).unwrap();
        let mut reopened = Workbook::open_xlsx(&broken).expect("opens with default styles");
        reopened.recalc().unwrap();
        assert_eq!(reopened.value(0, 1, 2).unwrap(), crate::Scalar::Number(84.0));
    }
    use super::*;

    fn book() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        wb.data()
            .create_table_from_sql(
                "sales",
                "SELECT * FROM (VALUES ('서울', 100.0::DOUBLE), ('부산', 250.0), ('서울', 300.0)) AS t(region, amount)",
            )
            .unwrap();
        wb
    }

    fn range(r0: i32, c0: i32, r1: i32, c1: i32) -> CellRange {
        CellRange { r0, c0, r1, c1 }
    }

    #[test]
    fn plain_formulas_use_the_calculation_engine() {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 1, 1, "2").unwrap();
        wb.set_input(0, 2, 1, "=A1*21").unwrap();
        assert_eq!(wb.value(0, 2, 1).unwrap(), Scalar::Number(42.0));
        assert_eq!(wb.input(0, 2, 1).unwrap(), "=A1*21");
    }

    #[test]
    fn new_workbooks_use_korean_excel_defaults() {
        let wb = Workbook::new().unwrap();
        assert_eq!(wb.workbook_font(), (DEFAULT_FONT.to_string(), 11.0));
        let l = wb.layout(0).unwrap();
        assert_eq!((l.default_col_width, l.default_row_height), (72.0, 22.0));
    }

    #[test]
    fn bridge_formula_follows_cell_inputs() {
        let mut wb = book();
        wb.set_input(0, 1, 2, "서울").unwrap();
        wb.set_input(0, 2, 2, "=SUMIFS(sales[amount], sales[region], B1) * 2").unwrap();
        assert_eq!(wb.value(0, 2, 2).unwrap(), Scalar::Number(800.0));
        wb.set_input(0, 3, 2, "=B2+1").unwrap();
        assert_eq!(wb.value(0, 3, 2).unwrap(), Scalar::Number(801.0));
        wb.set_input(0, 1, 2, "부산").unwrap();
        assert_eq!(wb.value(0, 2, 2).unwrap(), Scalar::Number(500.0));
        assert_eq!(wb.value(0, 3, 2).unwrap(), Scalar::Number(501.0));
    }

    #[test]
    fn bridge_arguments_may_be_any_expression_without_data_sheets() {
        let mut wb = Workbook::new().unwrap();
        wb.data()
            .create_table_from_sql(
                "orders",
                "SELECT * FROM (VALUES (DATE '2025-12-31', '서울', 100.0::DOUBLE), (DATE '2026-01-15', '부산', 250.0), \
                 (DATE '2026-02-01', '서울', 300.0), (DATE '2026-02-28', '서울', 40.0)) AS t(day, region, amount)",
            )
            .unwrap();
        // A1: a date; B1: a month text.
        wb.set_input(0, 1, 1, "2026-02-10").unwrap();
        let cases = [
            ("=SUMIFS(orders[amount], orders[day], \">=\"&DATE(2026,1,1))", 590.0),
            ("=SUMIFS(orders[amount], orders[day], \">=\"&DATE(YEAR(A1),MONTH(A1),1), orders[day], \"<=\"&EOMONTH(A1,0))", 340.0),
            ("=COUNTIFS(orders[day], \"<\"&A1-30)", 1.0),
            ("=SUMIFS(orders[amount], orders[amount], \">\"&MAX(50,A2), orders[region], LEFT(\"서울시\",2))", 400.0),
            ("=ROUND(AVERAGEIFS(orders[amount], orders[day], \">=\"&TEXT(A1,\"yyyy-mm\")&\"-01\"), 0)", 170.0),
            ("=XLOOKUP(DATE(2026,1,15), orders[day], orders[region])", f64::NAN),
        ];
        for (i, (formula, want)) in cases.iter().enumerate() {
            let row = 3 + i as i32;
            wb.set_input(0, row, 3, formula).unwrap();
            let got = wb.value(0, row, 3).unwrap();
            let error = wb.detail(0, row, 3).unwrap().bridge_error;
            if want.is_nan() {
                assert_eq!(got, Scalar::Text("부산".into()), "{formula}: {error:?}");
            } else {
                assert_eq!(got, Scalar::Number(*want), "{formula}: {error:?}");
            }
        }
        // The expression follows its inputs.
        wb.set_input(0, 1, 1, "2026-01-20").unwrap();
        assert_eq!(wb.value(0, 4, 3).unwrap(), Scalar::Number(250.0));
        // An expression that does not parse reports why.
        wb.set_input(0, 10, 3, "=SUMIFS(orders[amount], orders[region], A1+)").unwrap();
        assert!(matches!(wb.value(0, 10, 3).unwrap(), Scalar::Error(_)));
        let error = wb.detail(0, 10, 3).unwrap().bridge_error.unwrap();
        assert!(error.contains("A1+"), "{error}");
    }

    #[test]
    fn sumproduct_and_column_expressions_on_data_sheets() {
        let mut wb = Workbook::new().unwrap();
        wb.data()
            .create_table_from_sql(
                "orders",
                "SELECT * FROM (VALUES ('서울', 2, 10.0::DOUBLE), ('부산', 3, 20.0), ('서울', 0, 30.0)) AS t(region, qty, price)",
            )
            .unwrap();
        wb.set_input(0, 1, 1, "서울").unwrap(); // A1
        let cases = [
            ("=SUMPRODUCT(orders[qty],orders[price])", Scalar::Number(80.0)),
            ("=SUMPRODUCT((orders[region]=A1)*orders[price])", Scalar::Number(40.0)),
            ("=ROUND(SUM(orders[qty]*orders[price])/2, 0)", Scalar::Number(40.0)),
            // The inner data-sheet call is replaced by its value first.
            ("=SUMPRODUCT(--(orders[price]>AVERAGE(orders[price])))", Scalar::Number(1.0)),
            // An error value from the rows reaches the outer formula.
            ("=IFERROR(SUMPRODUCT(orders[price]/orders[qty]), -1)", Scalar::Number(-1.0)),
        ];
        for (i, (formula, want)) in cases.iter().enumerate() {
            let row = 3 + i as i32;
            wb.set_input(0, row, 2, formula).unwrap();
            let error = wb.detail(0, row, 2).unwrap().bridge_error;
            assert_eq!(wb.value(0, row, 2).unwrap(), *want, "{formula}: {error:?}");
        }
        // The criterion cell is a parameter: changing it recalculates.
        wb.set_input(0, 1, 1, "부산").unwrap();
        assert_eq!(wb.value(0, 4, 2).unwrap(), Scalar::Number(20.0));
    }

    #[test]
    fn statistics_and_distinct_counts_match_a_regular_sheet() {
        let mut wb = Workbook::new().unwrap();
        wb.data()
            .create_table_from_sql(
                "orders",
                "SELECT * FROM (VALUES
                    (10.0::DOUBLE, 'Kim', 'x'),
                    (4.0, 'kim', NULL),
                    (NULL, 'Lee', NULL),
                    (7.5, NULL, NULL),
                    (-2.0, 'Park', NULL),
                    (10.0, 'LEE', 'y')
                 ) AS t(amount, customer, note)",
            )
            .unwrap();
        // The same values in A1:C6 of the sheet.
        let rows: &[[&str; 3]] = &[
            ["10", "Kim", "x"],
            ["4", "kim", ""],
            ["", "Lee", ""],
            ["7.5", "", ""],
            ["-2", "Park", ""],
            ["10", "LEE", "y"],
        ];
        for (i, cells) in rows.iter().enumerate() {
            for (j, v) in cells.iter().enumerate() {
                if !v.is_empty() {
                    wb.set_input(0, 1 + i as i32, 1 + j as i32, v).unwrap();
                }
            }
        }
        let mut formulas: Vec<String> = [
            "=COUNT({a})",
            "=AVERAGE({a})",
            "=MIN({a})",
            "=MAX({a})",
            "=MEDIAN({a})",
            "=STDEV({a})",
            "=STDEV.S({a})",
            "=STDEVP({a})",
            "=_xlfn.STDEV.P({a})",
            "=VAR({a})",
            "=VAR.S({a})",
            "=VARP({a})",
            "=VAR.P({a})",
            "=PERCENTILE({a}, 0.9)",
            "=PERCENTILE.INC({a}, 0)",
            "=PERCENTILE.INC({a}, 1)",
            "=PERCENTILE.INC({a}, \"0.25\")",
            "=PERCENTILE.INC({a}, 1.5)",
            "=PERCENTILE.INC({a}, -0.1)",
            "=QUARTILE({a}, 1)",
            "=QUARTILE.INC({a}, 3.9)",
            "=QUARTILE.INC({a}, 5)",
            // Text only: nothing to count.
            "=MEDIAN({b})",
            "=AVERAGE({b})",
            "=STDEV.S({b})",
            "=VAR.P({b})",
            "=MIN({b})",
            "=COUNT({b})",
            // One number is not enough for a sample.
            "=STDEV.S({c})",
            "=COUNTA(UNIQUE({b}))",
            "=ROWS(UNIQUE({b}))",
            "=COUNTA(_xlfn.UNIQUE({a}))",
            "=ROWS(UNIQUE({c}))+1",
            // Column expressions: a blank is 0 once it is computed with.
            "=AVERAGE({a}*2)",
            "=MIN({a}+100)",
            "=MAX(-{a})",
            "=COUNT({a}*1)",
            "=MEDIAN({a}*2)",
            "=STDEV.S({a}/2)",
            "=PERCENTILE.INC({a}*10, 0.3)",
            "=AVERAGE({a}>0)",
            "=MAX({a}>0)",
            "=COUNT(1/{a})",
            "=AVERAGE(1/{a})",
            "=AVERAGE({b}*1)",
        ]
        .iter()
        .map(|f| f.to_string())
        .collect();
        // ROWS of a data column that is not UNIQUE stays an ordinary formula.
        formulas.push("=ROWS(A1:A6)".into());
        for (i, template) in formulas.iter().enumerate() {
            let row = 10 + i as i32;
            let data = template
                .replace("{a}", "orders[amount]")
                .replace("{b}", "orders[customer]")
                .replace("{c}", "orders[note]");
            let mut sheet =
                template.replace("{a}", "A1:A6").replace("{b}", "B1:B6").replace("{c}", "C1:C1");
            // The engine skips the blank of UNIQUE differently from Excel
            // (which lists it once), so count it here.
            // Excel ignores the TRUE/FALSE of an array in these functions, as
            // the data sheet does; the engine counts them.
            if template.contains(">0") {
                sheet = if template.starts_with("=AVERAGE") { "=1/0" } else { "=0" }.into();
            }
            if template.contains("UNIQUE") {
                sheet = match template.as_str() {
                    "=COUNTA(UNIQUE({b}))" | "=ROWS(UNIQUE({b}))" => "=4".into(),
                    "=COUNTA(_xlfn.UNIQUE({a}))" => "=5".into(),
                    _ => "=3+1".into(),
                };
            }
            wb.set_input(0, row, 5, &sheet).unwrap();
            wb.set_input(0, row, 6, &data).unwrap();
            let want = wb.value(0, row, 5).unwrap();
            let got = wb.value(0, row, 6).unwrap();
            let error = wb.detail(0, row, 6).unwrap().bridge_error;
            match (&want, &got) {
                (Scalar::Number(w), Scalar::Number(g)) => {
                    assert!((w - g).abs() <= 1e-12 * w.abs().max(1.0), "{data}: {g} != {w}")
                }
                _ => assert_eq!(got, want, "{data}: {error:?}"),
            }
        }
    }

    #[test]
    fn nested_data_sheet_bridge_calls_are_evaluated_inside_out() {
        let mut wb = book();
        wb.data()
            .create_table_from_sql(
                "sales",
                "SELECT * FROM (VALUES (1, '서울', 100.0::DOUBLE), (2, '부산', 250.0), (3, '서울', 300.0)) AS t(order_id, region, amount)",
            )
            .unwrap();
        wb.set_input(
            0,
            1,
            1,
            "=SUMIFS(sales[amount], sales[region], XLOOKUP(1, sales[order_id], sales[region]))",
        )
        .unwrap();
        assert_eq!(
            wb.value(0, 1, 1).unwrap(),
            Scalar::Number(400.0),
            "nested bridge diagnostic: {:?}",
            wb.detail(0, 1, 1).unwrap().bridge_error
        );
    }

    #[test]
    fn data_edits_invalidate_results() {
        let mut wb = book();
        wb.set_input(0, 1, 1, "=SUM(sales[amount])").unwrap();
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(650.0));
        wb.update_data_cell("sales", 1, "amount", "1000").unwrap();
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(1550.0));
    }

    #[test]
    fn broken_bridge_call_reports_a_reason() {
        let mut wb = book();
        wb.set_input(0, 1, 1, "=SUM(sales[nope])").unwrap();
        assert!(matches!(wb.value(0, 1, 1).unwrap(), Scalar::Error(_)));
        assert!(wb.detail(0, 1, 1).unwrap().bridge_error.unwrap().contains("nope"));
    }

    #[test]
    fn dquery_spills_into_the_sheet() {
        let mut wb = book();
        wb.set_input(0, 1, 1, "=DQUERY(\"SELECT region, SUM(amount) AS total FROM sales GROUP BY 1 ORDER BY 1\")")
            .unwrap();
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Text("region".into()));
        assert_eq!(wb.value(0, 2, 1).unwrap(), Scalar::Text("부산".into()));
        assert_eq!(wb.value(0, 3, 2).unwrap(), Scalar::Number(400.0));
    }

    #[test]
    fn undo_redo_covers_cells_and_bridges() {
        let mut wb = book();
        wb.set_input(0, 1, 1, "1").unwrap();
        wb.set_input(0, 1, 1, "=SUM(sales[amount])").unwrap();
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(650.0));
        wb.undo().unwrap();
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(1.0));
        assert_eq!(wb.input(0, 1, 1).unwrap(), "1");
        wb.redo().unwrap();
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(650.0));
        assert_eq!(wb.input(0, 1, 1).unwrap(), "=SUM(sales[amount])");
    }

    #[test]
    fn copy_paste_moves_references_in_both_engines() {
        let mut wb = book();
        wb.set_inputs(0, &[(1, 1, "서울".into()), (2, 1, "부산".into()), (1, 3, "10".into()), (2, 3, "20".into())])
            .unwrap();
        wb.set_input(0, 1, 2, "=SUMIFS(sales[amount], sales[region], A1)").unwrap(); // B1
        wb.set_input(0, 1, 4, "=C1*2").unwrap(); // D1
        let text = wb.copy(0, range(1, 2, 1, 4), false).unwrap();
        wb.paste(0, 2, 2, &text).unwrap(); // to B2:D2
        assert_eq!(wb.input(0, 2, 2).unwrap(), "=SUMIFS(sales[amount], sales[region], A2)");
        assert_eq!(wb.value(0, 2, 2).unwrap(), Scalar::Number(250.0));
        assert_eq!(wb.input(0, 2, 4).unwrap(), "=C2*2");
        // C1 (10) was pasted over C2 as part of the copied range, as in Excel.
        assert_eq!(wb.value(0, 2, 4).unwrap(), Scalar::Number(20.0));
        // One undo removes the whole paste.
        wb.undo().unwrap();
        assert_eq!(wb.input(0, 2, 2).unwrap(), "");
    }

    #[test]
    fn pasting_external_text_enters_values() {
        let mut wb = Workbook::new().unwrap();
        wb.paste(0, 1, 1, "1\t2\r\n3\t=A1+B1\r\n").unwrap();
        assert_eq!(wb.value(0, 2, 2).unwrap(), Scalar::Number(3.0));
    }

    #[test]
    fn fill_handle_repeats_bridge_formulas() {
        let mut wb = book();
        wb.set_inputs(0, &[(1, 1, "서울".into()), (2, 1, "부산".into()), (3, 1, "서울".into())]).unwrap();
        wb.set_input(0, 1, 2, "=COUNTIFS(sales[region], A1)").unwrap();
        wb.auto_fill(0, range(1, 2, 1, 2), range(1, 2, 3, 2)).unwrap();
        assert_eq!(wb.input(0, 3, 2).unwrap(), "=COUNTIFS(sales[region], A3)");
        assert_eq!(wb.value(0, 2, 2).unwrap(), Scalar::Number(1.0));
        assert_eq!(wb.value(0, 3, 2).unwrap(), Scalar::Number(2.0));
    }

    #[test]
    fn inserting_rows_moves_bridge_cells_and_their_references() {
        let mut wb = book();
        wb.set_input(0, 1, 1, "서울").unwrap();
        wb.set_input(0, 3, 2, "=SUMIFS(sales[amount], sales[region], A1)").unwrap();
        wb.insert_rows(0, 1, 2).unwrap();
        assert_eq!(wb.input(0, 5, 2).unwrap(), "=SUMIFS(sales[amount], sales[region], A3)");
        assert_eq!(wb.value(0, 5, 2).unwrap(), Scalar::Number(400.0));
        wb.undo().unwrap();
        assert_eq!(wb.input(0, 3, 2).unwrap(), "=SUMIFS(sales[amount], sales[region], A1)");
        wb.delete_rows(0, 1, 1).unwrap();
        assert!(matches!(wb.value(0, 2, 2).unwrap(), Scalar::Error(_) | Scalar::Number(_)));
        assert!(wb.input(0, 2, 2).unwrap().contains("#REF!"));
    }

    #[test]
    fn styles_and_status_bar() {
        let mut wb = Workbook::new().unwrap();
        wb.set_inputs(0, &[(1, 1, "1".into()), (2, 1, "2".into()), (3, 1, "x".into())]).unwrap();
        wb.set_style(0, range(1, 1, 1, 1), "font.b", "true").unwrap();
        wb.set_style(0, range(1, 1, 1, 1), "font.name", "굴림").unwrap();
        let d = wb.detail(0, 1, 1).unwrap();
        assert!(d.style.bold);
        assert_eq!(d.style.font, "굴림");
        let st = wb.selection_stats(0, range(1, 1, 3, 1)).unwrap();
        assert_eq!((st.count, st.numeric_count, st.sum, st.average), (3, 2, 3.0, Some(1.5)));
        wb.undo().unwrap();
        assert_eq!(wb.detail(0, 1, 1).unwrap().style.font, DEFAULT_FONT);
    }

    #[test]
    fn navigation_and_autosum() {
        let mut wb = Workbook::new().unwrap();
        wb.set_inputs(0, &[(1, 1, "1".into()), (2, 1, "2".into()), (3, 1, "3".into())]).unwrap();
        assert_eq!(wb.navigate_edge(0, 1, 1, Direction::Down).unwrap(), (3, 1));
        assert_eq!(wb.autosum_formula(0, 4, 1).unwrap(), "=SUM(A1:A3)");
        assert_eq!(wb.current_region(0, 2, 1).unwrap(), range(1, 1, 3, 1));
        assert_eq!(wb.find(0, "2", (1, 1), false).unwrap(), Some((2, 1)));
    }

    #[test]
    fn ctrl_enter_moves_relative_references() {
        let mut wb = Workbook::new().unwrap();
        wb.set_inputs(0, &[(1, 1, "1".into()), (2, 1, "2".into())]).unwrap();
        wb.fill_range_with(0, range(1, 2, 2, 2), "=A1*10").unwrap();
        assert_eq!(wb.value(0, 2, 2).unwrap(), Scalar::Number(20.0));
    }

    #[test]
    fn xlsx_round_trip_keeps_bridge_results() {
        let mut wb = book();
        wb.set_input(0, 1, 1, "=SUM(sales[amount])").unwrap();
        wb.set_input(0, 2, 1, "=A1/2").unwrap();
        let dir = std::env::temp_dir().join(format!("cellx-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.xlsx");
        wb.save_xlsx(&path).unwrap();
        wb.save_xlsx(&path).unwrap();
        let reopened = Workbook::open_xlsx(&path).unwrap();
        assert_eq!(reopened.value(0, 1, 1).unwrap(), Scalar::Number(650.0));
        assert_eq!(reopened.value(0, 2, 1).unwrap(), Scalar::Number(325.0));
        std::fs::remove_dir_all(&dir).ok();
    }
    #[test]
    fn saving_sql_results_follows_the_overwrite_rules() {
        let mut wb = book();
        wb.set_input(0, 1, 1, "=SUM(top[amount])").unwrap();
        let run = wb.run_sql_to_table("SELECT region, amount FROM sales WHERE amount > 150 -- 큰 주문", "top", false).unwrap();
        assert_eq!(run.rows, 2);
        assert_eq!(run.table.rows, 2);
        assert_eq!(run.table.name, "top");
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(550.0));

        // An existing sheet is replaced only when asked; formulas follow the new rows.
        let err = wb.run_sql_to_table("SELECT 1.0::DOUBLE AS amount", "TOP", false).unwrap_err();
        assert!(err.to_string().contains("이미 있습니다"), "{err}");
        let run = wb.run_sql_to_table("SELECT 1.0::DOUBLE AS amount", "TOP", true).unwrap();
        assert_eq!(run.table.name, "top");
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(1.0));

        // Never onto a sheet the query reads, even with replace.
        let err = wb.run_sql_to_table("SELECT * FROM sales WHERE amount > 0", "Sales", true).unwrap_err();
        assert!(err.to_string().contains("읽는 데이터 시트"), "{err}");
        assert_eq!(wb.data().table_info("sales").unwrap().rows, 3);
        assert!(matches!(wb.run_sql_to_table("SELECT 1 AS a", "bad name", true), Err(CellxError::InvalidName(_))));
        assert!(matches!(wb.run_sql_to_table("SELECT * FROM 'a.csv'", "x", true), Err(CellxError::UnsafeSql(_))));

        // `SELECT *` over a data sheet does not carry its row ids twice.
        let run = wb.run_sql_to_table("SELECT * FROM sales", "copy", false).unwrap();
        assert_eq!(run.table.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["region", "amount"]);

        let p = wb.preview_sql("SELECT region FROM sales", 1).unwrap();
        assert_eq!((p.rows.len(), p.truncated), (1, true));
    }

    #[test]
    fn a_cancelled_sql_run_keeps_the_existing_sheet() {
        let mut wb = Workbook::new().unwrap();
        wb.data()
            .create_table_from_sql("big", "SELECT i AS id, hash(i) % 1000003 AS v FROM range(3000000) r(i)")
            .unwrap();
        wb.data().create_table_from_sql("out", "SELECT 42 AS answer").unwrap();
        let monitor = wb.data().monitor();
        let canceller = std::thread::spawn(move || {
            let deadline = Instant::now() + std::time::Duration::from_secs(60);
            while Instant::now() < deadline {
                if monitor.snapshot().phase == crate::job::JobPhase::Querying {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    monitor.cancel();
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        });
        let result = wb.run_sql_to_table(
            "SELECT a.id, b.v FROM big a JOIN big b ON a.v = b.v % 7 ORDER BY b.v",
            "out",
            true,
        );
        canceller.join().unwrap();
        assert!(matches!(result, Err(CellxError::Cancelled)), "{:?}", result.map(|r| r.rows));
        let info = wb.data().table_info("out").unwrap();
        assert_eq!((info.rows, info.columns[0].name.as_str()), (1, "answer"));
    }

    #[test]
    fn bridge_cache_does_not_survive_table_drop_and_recreation() {
        let mut wb = book();
        wb.set_input(0, 1, 1, "=SUM(sales[amount])").unwrap();
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(650.0));

        wb.drop_table("sales").unwrap();
        wb.create_table_from_query("sales", "SELECT 7.0::DOUBLE AS amount").unwrap();
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(7.0));
    }

    fn read_xlsx(path: &Path) -> Vec<(String, Vec<Vec<calamine::Data>>)> {
        use calamine::Reader;
        let mut book = calamine::open_workbook_auto(path).unwrap();
        let names = book.sheet_names().to_vec();
        names.into_iter().map(|n| (n.clone(), book.worksheet_range(&n).unwrap().rows().map(|r| r.to_vec()).collect())).collect()
    }

    #[test]
    fn xlsx_with_data_sheets_adds_them_as_tabs() {
        use calamine::Data;
        let mut wb = book();
        wb.data()
            .create_table_from_sql(
                "events",
                "SELECT * FROM (VALUES (DATE '2026-03-10', TIMESTAMP '2026-03-10 12:00:00', 'a&b')) AS t(day, stamp, note)",
            )
            .unwrap();
        // A sheet already called `sales`: the data sheet's tab takes the next name.
        wb.rename_sheet(0, "sales").unwrap();
        wb.set_input(0, 1, 1, "=SUM(sales[amount])").unwrap();
        wb.set_input(0, 2, 1, "제목").unwrap();
        wb.set_style(0, range(2, 1, 2, 1), "font.b", "true").unwrap();
        let path = std::env::temp_dir().join(format!("cellx-with-data-{}.xlsx", std::process::id()));
        wb.save_xlsx_with_data_sheets(&path, None).unwrap();

        let sheets = read_xlsx(&path);
        let names: Vec<&str> = sheets.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["sales", "events", "sales (2)"]);
        // The formula over the data sheet keeps its value.
        assert_eq!(sheets[0].1[0][0], Data::Float(650.0));
        let events = &sheets[1].1;
        assert_eq!(events[0], vec![Data::String("day".into()), Data::String("stamp".into()), Data::String("note".into())]);
        // Dates keep a date format through the styles added to the workbook's own.
        assert!(matches!(events[1][0], Data::DateTime(d) if d.as_f64() == 46091.0), "{:?}", events[1][0]);
        assert!(matches!(events[1][1], Data::DateTime(d) if d.as_f64() == 46091.5), "{:?}", events[1][1]);
        assert_eq!(events[1][2], Data::String("a&b".into()));
        let sales = &sheets[2].1;
        assert_eq!(sales.len(), 4);
        assert_eq!(sales[3], vec![Data::String("서울".into()), Data::Float(300.0)]);

        // The calculation engine reads it back, with the sheet's own style
        // and the data tabs as plain sheets.
        let back = Workbook::open_xlsx(&path).unwrap();
        assert_eq!(back.sheet_names(), ["sales", "events", "sales (2)"]);
        assert_eq!(back.value(0, 1, 1).unwrap(), Scalar::Number(650.0));
        assert!(back.model().get_style_for_cell(0, 2, 1).unwrap().font.b);
        assert_eq!(back.value(2, 2, 2).unwrap(), Scalar::Number(100.0));
        let header = back.model().get_style_for_cell(2, 1, 1).unwrap();
        assert!(header.font.b);
        assert!(back.model().get_style_for_cell(1, 2, 2).unwrap().num_fmt.contains("hh"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn xlsx_with_data_sheets_splits_long_ones() {
        use calamine::Data;
        let mut wb = book();
        let bytes = wb.xlsx_bytes().unwrap();
        let path = std::env::temp_dir().join(format!("cellx-with-data-split-{}.xlsx", std::process::id()));
        wb.data().write_xlsx_with_data_sheets_split(&bytes, &["sales".to_string()], &path, 2).unwrap();
        let sheets = read_xlsx(&path);
        let names: Vec<&str> = sheets.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["Sheet1", "sales", "sales (2)"]);
        assert_eq!(sheets[1].1.len(), 3);
        assert_eq!(sheets[2].1, vec![vec![Data::String("region".into()), Data::String("amount".into())], vec![Data::String("서울".into()), Data::Float(300.0)]]);

        // No data sheets: the same file as plain 'Save as xlsx'.
        let mut plain = Workbook::new().unwrap();
        plain.save_xlsx_with_data_sheets(&path, None).unwrap();
        assert_eq!(read_xlsx(&path).len(), 1);
        let _ = std::fs::remove_file(&path);
    }
}
