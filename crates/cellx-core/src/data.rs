//! Data engine: large tables ("data sheets") stored in DuckDB.
//!
//! Every imported table gets a stable `_rid` column so that rows keep their
//! identity after sorting or filtering.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use duckdb::{params_from_iter, Connection, InterruptHandle};
use serde::{Deserialize, Serialize};

use crate::error::{CellxError, Result};
use crate::job::{JobMonitor, JobPhase};
use crate::sql_guard;
use crate::transform::{TransformPipeline, TransformPlan, TransformStep, TransformValue};
use crate::value::{from_duckdb, Scalar};

fn duckdb_parameters(values: &[TransformValue]) -> Vec<duckdb::types::Value> {
    values
        .iter()
        .map(|value| match value {
            TransformValue::Text(value) => duckdb::types::Value::Text(value.clone()),
            TransformValue::Number(value) => duckdb::types::Value::Double(*value),
            TransformValue::Boolean(value) => duckdb::types::Value::Boolean(*value),
        })
        .collect()
}

mod spreadsheet;
mod xlsx_export;
pub use spreadsheet::{
    is_spreadsheet, spreadsheet_schema, spreadsheet_sheets, SPREADSHEET_EXTENSIONS,
};
pub use xlsx_export::XLSX_DATA_ROWS_PER_SHEET;

/// Column kind as the bridge needs it to translate Excel criteria.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ColumnKind {
    Number,
    Text,
    Bool,
    Date,
    Timestamp,
    Other,
}

impl ColumnKind {
    fn from_duckdb_type(t: &str) -> Self {
        let t = t.to_ascii_uppercase();
        if t == "BOOLEAN" {
            ColumnKind::Bool
        } else if t == "DATE" {
            ColumnKind::Date
        } else if t.starts_with("TIMESTAMP") {
            ColumnKind::Timestamp
        } else if t.starts_with("DECIMAL")
            || matches!(
                t.as_str(),
                "TINYINT"
                    | "SMALLINT"
                    | "INTEGER"
                    | "BIGINT"
                    | "HUGEINT"
                    | "UTINYINT"
                    | "USMALLINT"
                    | "UINTEGER"
                    | "UBIGINT"
                    | "UHUGEINT"
                    | "FLOAT"
                    | "DOUBLE"
            )
        {
            ColumnKind::Number
        } else if t == "VARCHAR" || t.starts_with("VARCHAR") || t == "UUID" {
            ColumnKind::Text
        } else {
            ColumnKind::Other
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ColumnInfo {
    pub name: String,
    pub sql_type: String,
    pub kind: ColumnKind,
}

/// The first rows of a user SELECT (`DataStore::preview_user_select`).
#[derive(Debug, Clone, Serialize)]
pub struct SqlPreview {
    pub columns: Vec<ColumnInfo>,
    pub rows: Vec<Vec<Scalar>>,
    /// More rows than the limit (the total is not counted).
    pub truncated: bool,
    pub elapsed_ms: u64,
}

/// How a CSV file is read when the caller knows better than detection.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CsvOptions {
    /// Field delimiter; `None` detects it (`\t` for `.tsv`).
    pub delimiter: Option<String>,
    /// Whether the first line holds column names; `None` detects it.
    pub header: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TableInfo {
    pub name: String,
    pub rows: u64,
    pub columns: Vec<ColumnInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ColumnProfile {
    pub name: String,
    pub sql_type: String,
    pub null_count: u64,
    pub empty_count: u64,
    pub distinct_count: u64,
    pub min: Option<Scalar>,
    pub max: Option<Scalar>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TableProfile {
    pub table: String,
    pub row_count: u64,
    pub columns: Vec<ColumnProfile>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Page {
    pub columns: Vec<String>,
    /// Row ids (`_rid`) of the returned rows, for editing and selection.
    pub row_ids: Vec<i64>,
    pub rows: Vec<Vec<Scalar>>,
    /// Number of rows matching the filter (not just this page).
    pub total: u64,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct Sort {
    pub column: String,
    pub descending: bool,
}

/// Stable keyset position for a sorted page. The value is serialized as text
/// and cast back to the declared DuckDB column type in the next query.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SortCursor {
    pub value: Option<String>,
    pub rid: i64,
    /// Binds the cursor to its table version, filters, and sort definition.
    pub query_id: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct KeysetPage {
    pub page: Page,
    pub next_cursor: Option<SortCursor>,
}

/// A simple filter entered in the column header UI: an Excel-style criterion
/// such as `">=100"`, `"서울"` or `"*카드*"` applied to one column.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct ColumnFilter {
    pub column: String,
    pub criterion: String,
}

/// Hard cap for one grid request; callers cannot force unbounded result allocation.
const MAX_PAGE_SIZE: u64 = 5_000;

/// Pages of a sorted or filtered grid that end within this many rows are
/// read with ORDER BY … LIMIT, which DuckDB answers with a cheap top-N.
/// Deeper pages use a saved row order (see `PageView`).
const TOP_N_ROWS: u64 = 20_000;

/// The row order of one sort and filter of one table, saved in a temporary
/// table (`pos` → `_rid`) the first time the grid scrolls past `TOP_N_ROWS`.
/// Without it every page deep in a sorted 10-million-row sheet re-sorts the
/// whole table (1.4 s a page; 24 s at 100 million rows).
struct PageView {
    key: String,
    total: u64,
    deps: ViewDeps,
}

/// What a saved grid order or row count depends on. An edit to any other
/// column of the table leaves them valid (`DataStore::update_cell`).
#[derive(Clone)]
struct ViewDeps {
    table: String,
    /// Lowercase names of the sort and filter columns.
    columns: Vec<String>,
}

/// The matching-row count of one filter, keyed like `PageView`.
struct CachedCount {
    key: String,
    total: u64,
    deps: ViewDeps,
}

impl ViewDeps {
    fn new(table: &str, sort: Option<&Sort>, filters: &[ColumnFilter]) -> Self {
        let mut columns: Vec<String> = filters
            .iter()
            .filter(|f| !f.criterion.trim().is_empty())
            .map(|f| f.column.to_lowercase())
            .collect();
        if let Some(s) = sort {
            columns.push(s.column.to_lowercase());
        }
        Self {
            table: table.to_string(),
            columns,
        }
    }

    /// Moves `key` to the table's new version when `column` is not one it
    /// depends on; false when the entry must be dropped.
    fn rekey(&self, key: &mut String, table: &str, column: &str, old: u64, new: u64) -> bool {
        if !self.table.eq_ignore_ascii_case(table)
            || self.columns.iter().any(|c| c.eq_ignore_ascii_case(column))
        {
            return false;
        }
        let from = format!("{}\u{1}{old}\u{1}", self.table);
        if !key.starts_with(&from) {
            return false;
        }
        *key = format!("{}\u{1}{new}\u{1}{}", self.table, &key[from.len()..]);
        true
    }
}

const PAGE_VIEW_TABLE: &str = "_cellx_page_view";

fn col_table(store: &DataStore, table: &str) -> String {
    store
        .canonical_table(table)
        .unwrap_or_else(|| table.to_string())
}

/// The outcome of an incremental transformation run.
#[derive(Debug, Clone)]
pub struct IncrementalRun {
    pub table: TableInfo,
    /// Largest source `_rid` processed; the next run starts after it.
    pub watermark: i64,
    /// `source_signature` at the watermark, to validate the next run.
    pub signature: String,
    /// The output was rebuilt from the whole source (first run, or the source changed).
    pub full: bool,
}

pub struct DataStore {
    conn: Connection,
    schema_cache: HashMap<String, TableInfo>,
    /// Bumped on every change to a table; lets the bridge invalidate cached results.
    versions: HashMap<String, u64>,
    /// Monotonic generation across table creation, replacement and deletion.
    /// Prevents a dropped/recreated table from reusing an old cache version.
    version_clock: u64,
    /// Progress and cancellation of the long job running on this store.
    monitor: Arc<JobMonitor>,
    /// The saved row order of the grid's current sort and filter, if any.
    page_view: Option<PageView>,
    /// Matching-row count of the grid's current filter, by the same key.
    page_count: Option<CachedCount>,
    /// Which database this store is connected to; shared by its `share`s.
    db_id: u64,
    /// Dropped after the connection (fields drop in order), so DuckDB has
    /// closed its temp files before the folder goes.
    _spill: Arc<SpillDir>,
}

static NEXT_DB_ID: AtomicU64 = AtomicU64::new(1);

/// Where DuckDB writes what does not fit in memory (a big sort, join or
/// aggregate). For an in-memory database DuckDB would use `./.tmp`, which an
/// installed app usually cannot write. One folder per database, removed when
/// the last connection to it closes.
struct SpillDir(std::path::PathBuf);

impl Drop for SpillDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Table names must be usable inside Excel structured references (`sales[amount]`).
pub fn is_valid_table_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_alphabetic() || c == '_' => {}
        _ => return false,
    }
    name.len() <= 64 && chars.all(|c| c.is_alphanumeric() || c == '_')
}

impl DataStore {
    /// Opens (or creates) a project database file.
    pub fn open(path: &Path) -> Result<Self> {
        Self::configure_new(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::configure_new(Connection::open_in_memory()?)
    }

    fn configure_new(conn: Connection) -> Result<Self> {
        let db_id = NEXT_DB_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("cellx-spill-{}-{db_id}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let spill = Arc::new(SpillDir(dir));
        let escaped = spill.0.to_string_lossy().replace('\'', "''");
        conn.execute_batch(&format!("SET temp_directory = '{escaped}';"))?;
        // DuckDB's default is 80% of RAM; CELLX_MEMORY_LIMIT (e.g. "4GB") lowers it.
        if let Ok(limit) = std::env::var("CELLX_MEMORY_LIMIT") {
            let limit = limit.trim();
            if !limit.is_empty() && limit.chars().all(|c| c.is_ascii_alphanumeric() || c == '.') {
                conn.execute_batch(&format!("SET memory_limit = '{limit}';"))?;
            }
        }
        Self::configure(conn, db_id, spill)
    }

    /// Another connection to the same database, for a long job that must not
    /// hold the workbook: it sees the same tables and its writes are visible
    /// to this store. Its caches are its own; after it writes a table, call
    /// `mark_changed` on this store.
    pub fn share(&self) -> Result<Self> {
        Self::configure(self.conn.try_clone()?, self.db_id, self._spill.clone())
    }

    /// Identifies the database: a store and its `share`s have the same id.
    pub fn database_id(&self) -> u64 {
        self.db_id
    }

    /// Records that `table` was written through another connection (`share`),
    /// so cached schemas, grid orders and formula results are not reused.
    pub fn mark_changed(&mut self, table: &str) {
        self.touch(table);
    }

    fn configure(conn: Connection, db_id: u64, spill: Arc<SpillDir>) -> Result<Self> {
        // No silent downloads: CellX must work offline and never fetch code.
        conn.execute_batch(
            "SET autoinstall_known_extensions = false;
             SET autoload_known_extensions = false;",
        )?;
        // Lets the UI show how far an import or export is. Failing to turn it
        // on only loses the estimate.
        let _ = conn.set_query_progress_tracking(true);
        let monitor = Arc::new(JobMonitor::new(
            conn.interrupt_handle(),
            conn.progress_handle(),
        ));
        let mut store = DataStore {
            monitor,
            page_view: None,
            page_count: None,
            db_id,
            _spill: spill,
            conn,
            schema_cache: HashMap::new(),
            versions: HashMap::new(),
            version_clock: 0,
        };
        for name in store.table_names()? {
            store.version_clock = store.version_clock.saturating_add(1);
            store.versions.insert(name, store.version_clock);
        }
        Ok(store)
    }

    pub fn duckdb_version(&self) -> Result<String> {
        Ok(self
            .conn
            .query_row("SELECT version()", [], |r| r.get::<_, String>(0))?)
    }

    /// Progress and cancellation for the long job running on this store; safe
    /// to read and cancel from another thread while the job holds the store.
    pub fn monitor(&self) -> Arc<JobMonitor> {
        self.monitor.clone()
    }

    /// Runs `job` as one monitored job: an earlier cancel is cleared first,
    /// and an interrupted query comes back as `Cancelled`.
    fn monitored<T>(&mut self, job: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let monitor = self.monitor.clone();
        monitor.begin();
        let result = job(self);
        monitor.end();
        monitor.map_err(result)
    }

    pub fn interrupt_handle(&self) -> Arc<InterruptHandle> {
        self.conn.interrupt_handle()
    }

    pub fn table_names(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT table_name FROM information_schema.tables
             WHERE table_schema = 'main' AND table_name NOT LIKE '\\_cellx\\_%' ESCAPE '\\'
             ORDER BY table_name",
        )?;
        let names = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(names)
    }

    pub fn has_table(&self, name: &str) -> bool {
        self.versions.keys().any(|t| t.eq_ignore_ascii_case(name))
    }

    /// Canonical spelling of a table name (structured references are case-insensitive).
    pub fn canonical_table(&self, name: &str) -> Option<String> {
        self.versions
            .keys()
            .find(|t| t.eq_ignore_ascii_case(name))
            .cloned()
    }

    pub fn version(&self, table: &str) -> u64 {
        self.versions.get(table).copied().unwrap_or(0)
    }

    /// Imports a CSV, TSV or Parquet file.
    pub fn import_file(&mut self, path: &Path, table: &str) -> Result<TableInfo> {
        self.import_file_with_locale(path, table, "ko-KR")
    }

    /// Dates are detected from the file itself (ISO and the other common
    /// forms), not forced to the UI language, so a file imports the same way
    /// in every language. A CSV that is not UTF-8 or UTF-16 is read in the
    /// legacy encoding of `locale` (Korean: CP949/EUC-KR, Japanese:
    /// Shift_JIS, Simplified Chinese: GBK, Traditional Chinese: Big5,
    /// otherwise Windows-1252), the way Excel saves CSV files on Windows.
    pub fn import_file_with_locale(
        &mut self,
        path: &Path,
        table: &str,
        locale: &str,
    ) -> Result<TableInfo> {
        self.import_file_with_encoding(path, table, locale, None)
    }

    /// Imports with an explicit text encoding (`utf-8`, `utf-16`, `cp949`,
    /// `shift_jis`, `gbk`, `big5`, `windows-1252`), or `None`/`auto` to detect it.
    pub fn import_file_with_encoding(
        &mut self,
        path: &Path,
        table: &str,
        locale: &str,
        encoding: Option<&str>,
    ) -> Result<TableInfo> {
        self.monitored(|store| {
            store.import_inner(path, table, locale, encoding, &CsvOptions::default())
        })
    }

    /// Imports a CSV file with a fixed delimiter (`None`: detected) and, when
    /// `header` is false, every line as data (DuckDB names the columns
    /// `column0`, `column1`, …).
    pub fn import_csv_with_options(
        &mut self,
        path: &Path,
        table: &str,
        locale: &str,
        encoding: Option<&str>,
        options: &CsvOptions,
    ) -> Result<TableInfo> {
        self.monitored(|store| store.import_inner(path, table, locale, encoding, options))
    }

    fn import_inner(
        &mut self,
        path: &Path,
        table: &str,
        locale: &str,
        encoding: Option<&str>,
        csv: &CsvOptions,
    ) -> Result<TableInfo> {
        if !is_valid_table_name(table) {
            return Err(CellxError::InvalidName(table.to_string()));
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "parquet" {
            return self.import_with_reader(path, table, "read_parquet(?)".to_string());
        }
        let csv_reader = |encoding: &str| {
            let mut delimiter = match &csv.delimiter {
                Some(d) => format!(", delim = '{}'", d.replace('\'', "''")),
                None if ext == "tsv" => ", delim = '\\t'".to_string(),
                None => String::new(),
            };
            if let Some(header) = csv.header {
                delimiter.push_str(if header {
                    ", header = true"
                } else {
                    ", header = false"
                });
            }
            format!(
                "read_csv(?, auto_detect = true, sample_size = {CSV_TYPE_SAMPLE_ROWS}, ignore_errors = false, encoding = '{encoding}', decimal_separator = '.'{delimiter})"
            )
        };
        let chosen = match encoding.map(|e| e.trim().to_ascii_lowercase()) {
            None => None,
            Some(e) if e.is_empty() || e == "auto" => None,
            Some(e) => Some(
                TextEncoding::from_name(&e).ok_or_else(|| CellxError::CsvEncoding(e.clone()))?,
            ),
        };
        match chosen.unwrap_or_else(|| TextEncoding::Auto) {
            TextEncoding::Utf8 => return self.import_with_reader(path, table, csv_reader("utf-8")),
            TextEncoding::Utf16 => {
                return self.import_with_reader(path, table, csv_reader("utf-16"))
            }
            TextEncoding::Legacy(enc) => {
                return self.import_transcoded(path, table, enc, csv_reader("utf-8"))
            }
            TextEncoding::Auto => {}
        }

        let mut head = Vec::with_capacity(64 * 1024);
        File::open(path)?.take(64 * 1024).read_to_end(&mut head)?;
        match detect_encoding(&head, locale)? {
            TextEncoding::Utf16 => self.import_with_reader(path, table, csv_reader("utf-16")),
            TextEncoding::Legacy(enc) => {
                self.import_transcoded(path, table, enc, csv_reader("utf-8"))
            }
            _ => match self.import_with_reader(path, table, csv_reader("utf-8")) {
                // The first 64 KB were UTF-8 but a later part is not: guess from that part.
                Err(CellxError::CsvEncoding(_)) => {
                    let sample = non_utf8_sample(path)?;
                    let enc = match detect_encoding(&sample, locale)? {
                        TextEncoding::Legacy(enc) => enc,
                        _ => legacy_encoding(locale),
                    };
                    self.import_transcoded(path, table, enc, csv_reader("utf-8"))
                }
                other => other,
            },
        }
    }

    /// Imports several files into one data sheet: rows of the first file, then
    /// the next, each in its own order. Columns are matched by name; a column
    /// one file lacks is empty in its rows, and a column whose types differ
    /// between files takes the type that holds both (number and text: text).
    /// A `source_file` column (or `source_file_2`… when taken) says where each
    /// row came from. Nothing changes unless every file imports.
    pub fn import_combined(
        &mut self,
        sources: &[CombineSource],
        table: &str,
        locale: &str,
    ) -> Result<TableInfo> {
        if !is_valid_table_name(table) {
            return Err(CellxError::InvalidName(table.to_string()));
        }
        if sources.len() < 2 {
            return Err(CellxError::Bridge("합칠 파일을 2개 이상 선택하세요".into()));
        }
        self.monitored(|store| {
            let parts: Vec<String> = (0..sources.len()).map(|i| format!("_cellx_combine_{i}")).collect();
            let result = (|| -> Result<TableInfo> {
                let mut columns: Vec<String> = Vec::new();
                for (source, part) in sources.iter().zip(&parts) {
                    store.monitor.check()?;
                    let path = Path::new(&source.path);
                    let info = if spreadsheet::is_spreadsheet(path) {
                        store.import_spreadsheet_inner(path, part, source.sheet.as_deref(), source.header)?
                    } else {
                        store.import_inner(path, part, locale, source.encoding.as_deref(), &CsvOptions::default())?
                    };
                    for column in info.columns {
                        if !columns.iter().any(|c| c.eq_ignore_ascii_case(&column.name)) {
                            columns.push(column.name);
                        }
                    }
                }
                let mut origin = "source_file".to_string();
                let mut n = 2;
                while columns.iter().any(|c| c.eq_ignore_ascii_case(&origin)) {
                    origin = format!("source_file_{n}");
                    n += 1;
                }
                let selects = parts.iter().enumerate().map(|(i, part)| {
                    format!(
                        "SELECT {i} AS _cellx_part, _rid AS _cellx_row, ? AS {}, * EXCLUDE (_rid) FROM {}",
                        quote_ident(&origin),
                        quote_ident(part)
                    )
                }).collect::<Vec<_>>().join(" UNION ALL BY NAME ");
                let order = ["\"_cellx_part\"", "\"_cellx_row\""].join(", ");
                let projection = std::iter::once(quote_ident(&origin))
                    .chain(columns.iter().map(|c| quote_ident(c)))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sql = format!(
                    "CREATE OR REPLACE TABLE {} AS SELECT row_number() OVER (ORDER BY {order}) AS _rid, {projection} FROM ({selects}) AS _cellx_combined",
                    quote_ident(table)
                );
                let labels: Vec<String> = sources.iter().map(|s| {
                    Path::new(&s.path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| s.path.clone())
                }).collect();
                store.monitor.check()?;
                store.monitor.set_phase(JobPhase::Querying);
                store.conn.execute(&sql, duckdb::params_from_iter(labels.iter()))?;
                store.monitor.set_phase(JobPhase::Finishing);
                store.touch(table);
                store.table_info(table)
            })();
            for part in &parts {
                let _ = store.conn.execute_batch(&format!("DROP TABLE IF EXISTS {}", quote_ident(part)));
            }
            result
        })
    }

    /// The first lines of a text file as they would be read with `encoding`
    /// (or the detected one), for the import dialog's preview.
    pub fn preview_file(
        path: &Path,
        locale: &str,
        encoding: Option<&str>,
        lines: usize,
    ) -> Result<FilePreview> {
        let mut head = Vec::with_capacity(64 * 1024);
        File::open(path)?.take(64 * 1024).read_to_end(&mut head)?;
        let detected = match encoding.map(|e| e.trim().to_ascii_lowercase()) {
            Some(e) if !e.is_empty() && e != "auto" => {
                TextEncoding::from_name(&e).ok_or_else(|| CellxError::CsvEncoding(e.clone()))?
            }
            _ => detect_encoding(&head, locale)?,
        };
        let text = match detected {
            TextEncoding::Utf16 => {
                let (enc, skip) =
                    encoding_rs::Encoding::for_bom(&head).unwrap_or((encoding_rs::UTF_16LE, 0));
                enc.decode_without_bom_handling(&head[skip..])
                    .0
                    .into_owned()
            }
            TextEncoding::Legacy(enc) => enc.decode_without_bom_handling(&head).0.into_owned(),
            _ => {
                let body = head.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&head);
                String::from_utf8_lossy(body).into_owned()
            }
        };
        let mut out: Vec<String> = text.lines().take(lines + 1).map(str::to_string).collect();
        // The last line of the sample may be cut off.
        if out.len() > lines {
            out.truncate(lines);
        }
        Ok(FilePreview {
            encoding: detected.name().to_string(),
            lines: out,
        })
    }

    fn import_with_reader(
        &mut self,
        path: &Path,
        table: &str,
        reader: String,
    ) -> Result<TableInfo> {
        let path_text = path
            .to_str()
            .ok_or_else(|| CellxError::InvalidName(path.display().to_string()))?;
        let sql = format!(
            "CREATE OR REPLACE TABLE {t} AS SELECT row_number() OVER () AS _rid, * FROM {reader}",
            t = quote_ident(table)
        );
        self.monitor.check()?;
        self.monitor.set_phase(JobPhase::Querying);
        if let Err(error) = self.conn.execute(&sql, [path_text]) {
            self.monitor.check()?;
            let diagnostic = error.to_string().to_ascii_lowercase();
            if diagnostic.contains("utf-8")
                || diagnostic.contains("utf8")
                || diagnostic.contains("unicode")
            {
                return Err(CellxError::CsvEncoding("non-UTF-8 input".into()));
            }
            // Column types are guessed from a sample. When a value further down
            // does not fit (a "N/A" in a number column, a note in a date column),
            // guess again from every row, so the column becomes text instead of
            // the whole import failing.
            let sampled = format!("sample_size = {CSV_TYPE_SAMPLE_ROWS}");
            if is_csv_conversion_error(&diagnostic) && reader.contains(&sampled) {
                let full = reader.replace(&sampled, "sample_size = -1");
                return self.import_with_reader(path, table, full);
            }
            return Err(error.into());
        }
        self.monitor.set_phase(JobPhase::Finishing);
        self.touch(table);
        self.table_info(table)
    }

    /// Inspects a local CSV, TSV, or Parquet file without importing or mutating a data sheet.
    /// The schema is read directly from DuckDB's file readers using a bound path parameter.
    /// The text encoding is detected as on import; a file in a legacy encoding is
    /// read through a converted sample of its first 8 MB.
    pub fn inspect_file_schema(&self, path: &Path, locale: &str) -> Result<Vec<ColumnInfo>> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let describe = |file: &Path, reader: String| -> Result<Vec<ColumnInfo>> {
            let path_text = file
                .to_str()
                .ok_or_else(|| CellxError::InvalidName(file.display().to_string()))?;
            let mut stmt = self
                .conn
                .prepare(&format!("DESCRIBE SELECT * FROM {reader}"))?;
            let columns = stmt
                .query_map([path_text], |row| {
                    let name: String = row.get(0)?;
                    let sql_type: String = row.get(1)?;
                    Ok(ColumnInfo {
                        kind: ColumnKind::from_duckdb_type(&sql_type),
                        name,
                        sql_type,
                    })
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(columns)
        };
        if ext == "parquet" {
            return describe(path, "read_parquet(?)".to_string());
        }
        let csv_reader = |encoding: &str| {
            let delimiter = if ext == "tsv" { ", delim = '\\t'" } else { "" };
            format!(
                "read_csv(?, auto_detect = true, sample_size = {CSV_TYPE_SAMPLE_ROWS}, ignore_errors = false, encoding = '{encoding}', decimal_separator = '.'{delimiter})"
            )
        };
        let mut head = Vec::with_capacity(64 * 1024);
        File::open(path)?.take(64 * 1024).read_to_end(&mut head)?;
        match detect_encoding(&head, locale)? {
            TextEncoding::Utf16 => describe(path, csv_reader("utf-16")),
            TextEncoding::Legacy(enc) => {
                static INSPECT_ID: AtomicU64 = AtomicU64::new(1);
                let id = INSPECT_ID.fetch_add(1, Ordering::Relaxed);
                let temp = std::env::temp_dir()
                    .join(format!("cellx-inspect-{}-{id}.{ext}", std::process::id()));
                let result = (|| -> Result<Vec<ColumnInfo>> {
                    let mut sample = Vec::with_capacity(8 << 20);
                    File::open(path)?.take(8 << 20).read_to_end(&mut sample)?;
                    // Whole lines only.
                    if let Some(end) = sample.iter().rposition(|&b| b == b'\n') {
                        sample.truncate(end + 1);
                    }
                    let (text, _) = enc.decode_without_bom_handling(&sample);
                    fs::write(&temp, text.as_bytes())?;
                    describe(&temp, csv_reader("utf-8"))
                })();
                let _ = fs::remove_file(&temp);
                result
            }
            _ => describe(path, csv_reader("utf-8")),
        }
    }

    /// Converts a CSV from a legacy encoding to a temporary UTF-8 file, a
    /// megabyte at a time, and imports that. Bytes that are not valid in the
    /// encoding make it an encoding error rather than silent replacement.
    fn import_transcoded(
        &mut self,
        path: &Path,
        table: &str,
        encoding: &'static encoding_rs::Encoding,
        reader: String,
    ) -> Result<TableInfo> {
        static TRANSCODE_ID: AtomicU64 = AtomicU64::new(1);
        let id = TRANSCODE_ID.fetch_add(1, Ordering::Relaxed);
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("csv");
        let temp =
            std::env::temp_dir().join(format!("cellx-import-{}-{id}.{ext}", std::process::id()));
        let result = (|| -> Result<TableInfo> {
            transcode_to_utf8(path, &temp, encoding, &self.monitor)?;
            self.import_with_reader(&temp, table, reader)
        })();
        let _ = fs::remove_file(&temp);
        result
    }

    /// Creates a table from rows already in memory (used by tests and pasted data).
    pub fn create_table_from_sql(&mut self, table: &str, select_sql: &str) -> Result<TableInfo> {
        if !is_valid_table_name(table) {
            return Err(CellxError::InvalidName(table.to_string()));
        }
        let sql = format!(
            "CREATE OR REPLACE TABLE {t} AS SELECT row_number() OVER () AS _rid, * FROM (\n{select_sql}\n)",
            t = quote_ident(table)
        );
        self.monitored(|store| {
            store.monitor.set_phase(JobPhase::Querying);
            store.conn.execute_batch(&sql)?;
            store.monitor.set_phase(JobPhase::Finishing);
            store.touch(table);
            store.table_info(table)
        })
    }

    /// The largest value of `column` in data sheet `table`, as a literal for
    /// a source database's SQL: numbers bare, anything else (dates, times,
    /// text) quoted. `None` when the column holds no value.
    pub fn max_literal(&self, table: &str, column: &str) -> Result<Option<String>> {
        let c = quote_ident(column);
        let (value, kind): (Option<String>, String) = self.conn.query_row(
            &format!(
                "SELECT CAST(max({c}) AS VARCHAR), typeof(max({c})) FROM {}",
                quote_ident(table)
            ),
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let numeric = matches!(
            kind.split('(').next().unwrap_or(""),
            "TINYINT"
                | "SMALLINT"
                | "INTEGER"
                | "BIGINT"
                | "HUGEINT"
                | "UTINYINT"
                | "USMALLINT"
                | "UINTEGER"
                | "UBIGINT"
                | "FLOAT"
                | "DOUBLE"
                | "DECIMAL"
        );
        Ok(value.map(|v| {
            if numeric {
                v
            } else {
                format!("'{}'", v.replace('\'', "''"))
            }
        }))
    }

    /// Adds the rows of a CSV, TSV or Parquet file to data sheet `table`,
    /// matching columns by name; the new rows are numbered after the last.
    pub fn append_file(&mut self, path: &Path, table: &str, locale: &str) -> Result<TableInfo> {
        if !is_valid_table_name(table) {
            return Err(CellxError::InvalidName(table.to_string()));
        }
        const STAGING: &str = "_cellx_append_staging";
        self.import_inner(path, STAGING, locale, None, &CsvOptions::default())?;
        let t = quote_ident(table);
        let result = self.conn.execute_batch(&format!(
            "INSERT INTO {t} BY NAME SELECT * EXCLUDE (_rid), (SELECT coalesce(max(_rid), 0) FROM {t}) + _rid AS _rid FROM {}",
            quote_ident(STAGING)
        ));
        self.drop_table(STAGING)?;
        result?;
        self.touch(table);
        self.table_info(table)
    }

    pub fn drop_table(&mut self, table: &str) -> Result<()> {
        let canonical = self
            .canonical_table(table)
            .unwrap_or_else(|| table.to_string());
        self.conn
            .execute_batch(&format!("DROP TABLE IF EXISTS {}", quote_ident(table)))?;
        self.versions.remove(&canonical);
        self.schema_cache.remove(&canonical);
        Ok(())
    }

    fn touch(&mut self, table: &str) {
        let canonical = self
            .canonical_table(table)
            .unwrap_or_else(|| table.to_string());
        self.version_clock = self.version_clock.saturating_add(1);
        self.versions.insert(canonical.clone(), self.version_clock);
        self.schema_cache.remove(&canonical);
    }

    pub fn table_info(&mut self, table: &str) -> Result<TableInfo> {
        if let Some(info) = self.schema_cache.get(table) {
            return Ok(info.clone());
        }
        let mut stmt = self.conn.prepare(
            "SELECT column_name, data_type FROM information_schema.columns
             WHERE table_schema = 'main' AND table_name = ? ORDER BY ordinal_position",
        )?;
        let columns = stmt
            .query_map([table], |r| {
                let name: String = r.get(0)?;
                let sql_type: String = r.get(1)?;
                Ok(ColumnInfo {
                    kind: ColumnKind::from_duckdb_type(&sql_type),
                    name,
                    sql_type,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if columns.is_empty() {
            return Err(CellxError::UnknownTable(table.to_string()));
        }
        let rows: i64 = self.conn.query_row(
            &format!("SELECT count(*) FROM {}", quote_ident(table)),
            [],
            |r| r.get(0),
        )?;
        let info = TableInfo {
            name: table.to_string(),
            rows: rows as u64,
            columns: columns.into_iter().filter(|c| c.name != "_rid").collect(),
        };
        self.schema_cache.insert(table.to_string(), info.clone());
        Ok(info)
    }

    pub fn column(&mut self, table: &str, column: &str) -> Result<ColumnInfo> {
        let info = self.table_info(table)?;
        info.columns
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(column))
            .cloned()
            .ok_or_else(|| CellxError::UnknownColumn(format!("{table}[{column}]")))
    }

    /// Computes bounded, column-level data quality statistics without loading table rows.
    /// All identifiers come from the inspected schema and are quoted before SQL construction.
    pub fn profile(&mut self, table: &str) -> Result<TableProfile> {
        let info = self.table_info(table)?;
        let mut expressions = Vec::with_capacity(info.columns.len() * 5);
        for column in &info.columns {
            let ident = quote_ident(&column.name);
            let empty_expr = if column.kind == ColumnKind::Text {
                format!("count(*) FILTER (WHERE {ident} = '')")
            } else {
                "CAST(0 AS BIGINT)".to_string()
            };
            expressions.push(format!("count(*) FILTER (WHERE {ident} IS NULL)"));
            expressions.push(empty_expr);
            expressions.push(format!("count(DISTINCT {ident})"));
            expressions.push(format!("min({ident})"));
            expressions.push(format!("max({ident})"));
        }
        // One aggregate query avoids rescanning a large table once per column.
        let sql = format!(
            "SELECT {} FROM {}",
            expressions.join(", "),
            quote_ident(table)
        );
        let (_, rows, _) = self.rows(&sql, &[], 1)?;
        let values = rows
            .into_iter()
            .next()
            .ok_or_else(|| CellxError::Bridge("데이터 프로파일을 계산하지 못했습니다".into()))?;
        let count = |value: &Scalar| match value {
            Scalar::Number(n) if n.is_finite() && *n >= 0.0 => *n as u64,
            _ => 0,
        };
        let mut columns = Vec::with_capacity(info.columns.len());
        for (index, column) in info.columns.iter().enumerate() {
            let offset = index * 5;
            columns.push(ColumnProfile {
                name: column.name.clone(),
                sql_type: column.sql_type.clone(),
                null_count: count(&values[offset]),
                empty_count: count(&values[offset + 1]),
                distinct_count: count(&values[offset + 2]),
                min: if values[offset + 3] == Scalar::Empty {
                    None
                } else {
                    Some(values[offset + 3].clone())
                },
                max: if values[offset + 4] == Scalar::Empty {
                    None
                } else {
                    Some(values[offset + 4].clone())
                },
            });
        }
        Ok(TableProfile {
            table: info.name,
            row_count: info.rows,
            columns,
        })
    }

    /// Builds a validated transformation plan against the current source schema.
    ///
    /// Planning does not execute SQL or modify the source table. The caller can
    /// inspect the generated SQL and bound parameters before scheduling execution.
    pub fn plan_transform(&mut self, pipeline: &TransformPipeline) -> Result<TransformPlan> {
        self.plan_transform_reading(pipeline).map(|(plan, _)| plan)
    }

    /// `plan_transform`, with the data sheets the pipeline's SQL steps read
    /// as checked now (canonical names, first-seen order).
    fn plan_transform_reading(
        &mut self,
        pipeline: &TransformPipeline,
    ) -> Result<(TransformPlan, Vec<String>)> {
        let info = self.table_info(&pipeline.source_table)?;
        let columns = info
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect::<Vec<_>>();
        let mut joined_schemas = HashMap::new();
        for table in pipeline.join_union_tables() {
            let joined = self.table_info(&table)?;
            joined_schemas.insert(
                joined.name,
                joined
                    .columns
                    .iter()
                    .map(|column| column.name.clone())
                    .collect(),
            );
        }
        // Some steps need facts the recipe does not hold, found by binding a
        // probe of the steps before them, in step order (a later probe compiles
        // the earlier steps with what was found).
        // - Unpivot puts several columns in one value column. DuckDB needs one
        //   type for it, so when the columns' types do not combine (number and
        //   text, say) the values become text.
        // - A SQL step's result columns (docs/design/sql-editor.md 4.3).
        let mut text_unpivots = HashSet::new();
        let mut sql_columns = HashMap::new();
        let mut sql_tables: Vec<String> = Vec::new();
        for (index, step) in pipeline.steps.iter().enumerate() {
            if !matches!(
                step,
                TransformStep::UnpivotColumns { .. } | TransformStep::Sql { .. }
            ) {
                continue;
            }
            let prefix = TransformPipeline {
                source_table: pipeline.source_table.clone(),
                steps: pipeline.steps[..index].to_vec(),
            };
            let plan = prefix.compile_with_options(
                &columns,
                &joined_schemas,
                &text_unpivots,
                &sql_columns,
            )?;
            let parameters = duckdb_parameters(&plan.parameters);
            match step {
                TransformStep::UnpivotColumns {
                    columns: selected, ..
                } => {
                    let Some(values) = selected
                        .iter()
                        .map(|name| {
                            plan.output_columns
                                .iter()
                                .find(|column| column.eq_ignore_ascii_case(name))
                                .map(|column| quote_ident(column))
                        })
                        .collect::<Option<Vec<_>>>()
                    else {
                        continue;
                    };
                    let probe = format!(
                        "SELECT [{}] FROM ({}) AS {} LIMIT 0",
                        values.join(", "),
                        plan.sql,
                        quote_ident("_cellx_probe")
                    );
                    let combines = self
                        .conn
                        .prepare(&probe)
                        .and_then(|mut statement| {
                            statement
                                .query(params_from_iter(parameters.iter()))
                                .map(|_| ())
                        })
                        .is_ok();
                    if !combines {
                        text_unpivots.insert(index);
                    }
                }
                TransformStep::Sql { sql, .. } => {
                    let analysis = self.analyze_step_sql(sql)?;
                    for table in analysis.tables {
                        if !sql_tables.contains(&table) {
                            sql_tables.push(table);
                        }
                    }
                    let body =
                        crate::transform::sql_step_query(&plan.sql, &plan.output_columns, sql)?;
                    let probe = format!(
                        "SELECT * FROM ({body}) AS {} LIMIT 0",
                        quote_ident("_cellx_probe")
                    );
                    let mut statement = self.conn.prepare(&probe)?;
                    statement.execute(params_from_iter(parameters.iter()))?;
                    let names = statement.column_names();
                    crate::transform::check_sql_step_columns(&names)?;
                    sql_columns.insert(index, names);
                }
                _ => {}
            }
        }
        let plan = pipeline.compile_with_options(
            &columns,
            &joined_schemas,
            &text_unpivots,
            &sql_columns,
        )?;
        Ok((plan, sql_tables))
    }

    /// The read-only check (4.1) of a pipeline SQL step's statement, in which
    /// the previous steps' result is the CTE `input`.
    pub fn analyze_step_sql(&self, sql: &str) -> Result<sql_guard::SqlAnalysis> {
        let statement = sql_guard::trim_statement(sql)?;
        let json: String =
            self.conn
                .query_row("SELECT json_serialize_sql(?::VARCHAR)", [statement], |r| {
                    r.get(0)
                })?;
        sql_guard::analyze_json_in_scope(&json, &["input"], |name| self.canonical_table(name))
    }

    /// Sets each SQL step's `tables` to the data sheets its statement reads
    /// now (4.3), so a saved recipe orders automatic reports and guards its
    /// inputs even when the screen sent an empty or stale list.
    pub fn fill_sql_step_tables(&self, pipeline: &mut TransformPipeline) -> Result<()> {
        for step in &mut pipeline.steps {
            if let TransformStep::Sql { sql, tables } = step {
                *tables = self.analyze_step_sql(sql)?.tables;
            }
        }
        Ok(())
    }

    /// The SQL editor's "save as recipe" (design 2): a pipeline of one SQL
    /// step whose source is the first data sheet the statement reads. The
    /// statement keeps reading its sheets by name; a `SELECT *` that carries
    /// the internal row id is wrapped to leave it out, as the editor's own
    /// run does. A statement that reads no data sheet, or one named `input`
    /// (the step's CTE would hide it), cannot be a recipe.
    pub fn sql_recipe_pipeline(&self, sql: &str) -> Result<TransformPipeline> {
        let (analysis, query, _) = self.prepare_user_select(sql)?;
        if analysis
            .tables
            .iter()
            .any(|t| t.eq_ignore_ascii_case("input"))
        {
            return Err(CellxError::Bridge(
                "input 데이터 시트를 읽는 SQL은 레시피로 저장할 수 없습니다 (SQL 단계에서는 앞 단계 결과를 뜻합니다)".into(),
            ));
        }
        let Some(source) = analysis.tables.first().cloned() else {
            return Err(CellxError::Bridge(
                "데이터 시트를 읽는 SQL만 레시피로 저장할 수 있습니다".into(),
            ));
        };
        let step_sql = if query.starts_with("SELECT * EXCLUDE (_rid) FROM (") {
            query
        } else {
            sql_guard::trim_statement(sql)?.to_string()
        };
        let mut pipeline = TransformPipeline {
            source_table: source,
            steps: vec![TransformStep::Sql {
                sql: step_sql,
                tables: Vec::new(),
            }],
        };
        self.fill_sql_step_tables(&mut pipeline)?;
        Ok(pipeline)
    }

    /// The distinct non-null values of `column` in the pipeline's output, as
    /// text in first-appearance (row) order, at most `limit` of them: Power
    /// Query's `List.Distinct(t[열])` for a pivot's value list.
    pub fn distinct_values(
        &mut self,
        pipeline: &TransformPipeline,
        column: &str,
        limit: usize,
    ) -> Result<Vec<String>> {
        let plan = self.plan_transform(pipeline)?;
        let actual = plan
            .output_columns
            .iter()
            .find(|name| name.eq_ignore_ascii_case(column))
            .ok_or_else(|| CellxError::UnknownColumn(column.to_string()))?;
        let sql = format!(
            "SELECT v FROM (SELECT CAST({} AS VARCHAR) AS v, {} AS r FROM ({}) AS {}) WHERE v IS NOT NULL GROUP BY v ORDER BY min(r) LIMIT {}",
            quote_ident(actual),
            quote_ident("_rid"),
            plan.sql,
            quote_ident("_cellx_distinct"),
            limit
        );
        let (_, rows, _) = self.rows(&sql, &duckdb_parameters(&plan.parameters), limit)?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row.into_iter().next() {
                Some(Scalar::Text(text)) => Some(text),
                _ => None,
            })
            .collect())
    }

    /// Returns a bounded preview without materializing or modifying a table.
    pub fn preview_transform(
        &mut self,
        pipeline: &TransformPipeline,
        max_rows: usize,
    ) -> Result<(Vec<String>, Vec<Vec<Scalar>>, bool)> {
        let plan = self.plan_transform(pipeline)?;
        let parameters = plan
            .parameters
            .iter()
            .map(|value| match value {
                TransformValue::Text(value) => duckdb::types::Value::Text(value.clone()),
                TransformValue::Number(value) => duckdb::types::Value::Double(*value),
                TransformValue::Boolean(value) => duckdb::types::Value::Boolean(*value),
            })
            .collect::<Vec<_>>();
        let visible_limit = max_rows.clamp(1, 500);
        let limit = visible_limit.saturating_add(1);
        let sql = format!(
            "SELECT * FROM ({}) AS {} LIMIT {}",
            plan.sql,
            quote_ident("_cellx_preview"),
            limit
        );
        let (mut columns, mut rows, engine_truncated) = self.rows(&sql, &parameters, limit)?;
        let truncated = engine_truncated || rows.len() > visible_limit;
        rows.truncate(visible_limit);
        // _rid is retained for stable internal ordering, but hidden in previews.
        if columns.first().is_some_and(|name| name == "_rid") {
            columns.remove(0);
            for row in &mut rows {
                if !row.is_empty() {
                    row.remove(0);
                }
            }
        }
        Ok((columns, rows, truncated))
    }

    /// Executes a validated pipeline into a separate data sheet.
    ///
    /// The source is never modified. The output is replaced only after DuckDB
    /// successfully evaluates the parameterized CREATE TABLE AS statement.
    pub fn execute_transform(
        &mut self,
        output_table: &str,
        pipeline: &TransformPipeline,
    ) -> Result<TableInfo> {
        if !is_valid_table_name(output_table) {
            return Err(CellxError::InvalidName(output_table.to_string()));
        }
        if output_table.eq_ignore_ascii_case(&pipeline.source_table)
            || pipeline
                .required_join_tables()
                .iter()
                .any(|table| output_table.eq_ignore_ascii_case(table))
        {
            return Err(CellxError::Bridge(
                "변환 결과를 원본 또는 조인·UNION 입력 데이터 시트에 덮어쓸 수 없습니다".into(),
            ));
        }

        let (plan, sql_tables) = self.plan_transform_reading(pipeline)?;
        // The SQL steps' tables as checked now, which may differ from the
        // saved list if the statement was edited outside CellX.
        if sql_tables
            .iter()
            .any(|table| output_table.eq_ignore_ascii_case(table))
        {
            return Err(CellxError::Bridge(
                "변환 결과를 SQL 단계가 읽는 데이터 시트에 덮어쓸 수 없습니다".into(),
            ));
        }
        let parameters = plan
            .parameters
            .iter()
            .map(|value| match value {
                TransformValue::Text(value) => duckdb::types::Value::Text(value.clone()),
                TransformValue::Number(value) => duckdb::types::Value::Double(*value),
                TransformValue::Boolean(value) => duckdb::types::Value::Boolean(*value),
            })
            .collect::<Vec<_>>();
        let sql = format!(
            "CREATE OR REPLACE TABLE {} AS {}",
            quote_ident(output_table),
            plan.sql
        );
        self.conn
            .execute(&sql, params_from_iter(parameters.iter()))?;
        self.touch(output_table);
        self.table_info(output_table)
    }

    /// Returns the largest stable source row ID. CellX imports assign monotonically
    /// increasing _rid values, which are used as the append-only incremental watermark.
    pub fn max_row_id(&self, table: &str) -> Result<i64> {
        if !self.has_table(table) {
            return Err(CellxError::UnknownTable(table.to_string()));
        }
        let value: i64 = self.conn.query_row(
            &format!(
                "SELECT COALESCE(MAX({}), 0)::BIGINT FROM {}",
                quote_ident("_rid"),
                quote_ident(table)
            ),
            [],
            |row| row.get(0),
        )?;
        Ok(value)
    }

    /// A signature of the rows of `table` with `_rid <= up_to_rid`: their count
    /// and the XOR of their row hashes. An incremental checkpoint is only valid
    /// while this is unchanged — re-importing the source renumbers `_rid`, and
    /// an edit changes a row that was already processed.
    pub fn source_signature(&self, table: &str, up_to_rid: i64) -> Result<String> {
        if !self.has_table(table) {
            return Err(CellxError::UnknownTable(table.to_string()));
        }
        let (count, digest): (i64, String) = self.conn.query_row(
            &format!(
                "SELECT count(*)::BIGINT, CAST(COALESCE(bit_xor(hash(s)), 0) AS VARCHAR) FROM {} AS s WHERE s._rid <= ?",
                quote_ident(table)
            ),
            [up_to_rid],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok(format!("{up_to_rid}:{count}:{digest}"))
    }

    /// Appends only rows with source _rid greater than the saved watermark.
    ///
    /// Incremental execution is intentionally restricted to row-preserving,
    /// append-only pipelines. Joins, aggregates, sorting, and limits need a full
    /// recomputation because a new source row can change existing output rows.
    pub fn execute_transform_incremental(
        &mut self,
        output_table: &str,
        pipeline: &TransformPipeline,
        last_source_rid: Option<i64>,
        last_signature: Option<&str>,
    ) -> Result<IncrementalRun> {
        if !is_valid_table_name(output_table) {
            return Err(CellxError::InvalidName(output_table.to_string()));
        }
        if output_table.eq_ignore_ascii_case(&pipeline.source_table)
            || pipeline
                .required_join_tables()
                .iter()
                .any(|table| output_table.eq_ignore_ascii_case(table))
        {
            return Err(CellxError::Bridge(
                "변환 결과를 원본 또는 조인·UNION 입력 데이터 시트에 덮어쓸 수 없습니다".into(),
            ));
        }
        if pipeline.steps.iter().any(|step| {
            matches!(
                step,
                TransformStep::Join { .. }
                    | TransformStep::Union { .. }
                    | TransformStep::Window { .. }
                    | TransformStep::GroupBy { .. }
                    | TransformStep::Sort { .. }
                    | TransformStep::Limit { .. }
                    | TransformStep::Skip { .. }
                    | TransformStep::AddIndex { .. }
                    | TransformStep::UnpivotColumns { .. }
                    | TransformStep::FillDown { .. }
                    | TransformStep::PivotColumn { .. }
                    | TransformStep::Sql { .. }
            )
        }) {
            return Err(CellxError::Bridge(
                "증분 실행은 행 단위 필터·열 선택·이름 변경·형 변환만 지원합니다. 조인, UNION, 윈도 함수, 집계, 정렬, 행 제한, 열 피벗, 열 피벗 해제, 아래로·위로 채우기, SQL 단계는 전체 실행을 사용하세요".into()
            ));
        }
        let source_watermark = self.max_row_id(&pipeline.source_table)?;
        // The rows already processed must be exactly as they were; otherwise
        // the source was replaced or edited and the output is rebuilt.
        let checkpoint = match (last_source_rid, last_signature) {
            (Some(rid), Some(signature))
                if self.has_table(output_table)
                    && self.source_signature(&pipeline.source_table, rid)? == signature =>
            {
                Some(rid)
            }
            _ => None,
        };
        let Some(last_rid) = checkpoint else {
            let table = self.execute_transform(output_table, pipeline)?;
            let signature = self.source_signature(&pipeline.source_table, source_watermark)?;
            return Ok(IncrementalRun {
                table,
                watermark: source_watermark,
                signature,
                full: true,
            });
        };
        if !self.has_table(output_table) {
            return Err(CellxError::Bridge(
                "증분 실행 대상 시트가 없습니다. 먼저 전체 실행으로 기준 데이터를 생성하세요"
                    .into(),
            ));
        }
        let plan = self.plan_transform(pipeline)?;
        let existing = self.table_info(output_table)?;
        let expected = plan
            .output_columns
            .iter()
            .map(|name| name.to_ascii_lowercase())
            .collect::<Vec<_>>();
        let actual = existing
            .columns
            .iter()
            .map(|column| column.name.to_ascii_lowercase())
            .collect::<Vec<_>>();
        if expected != actual {
            return Err(CellxError::Bridge("증분 실행 대상 시트의 열 구조가 현재 파이프라인과 다릅니다. 전체 실행으로 다시 생성하세요".into()));
        }
        let mut parameters = plan
            .parameters
            .iter()
            .map(|value| match value {
                TransformValue::Text(value) => duckdb::types::Value::Text(value.clone()),
                TransformValue::Number(value) => duckdb::types::Value::Double(*value),
                TransformValue::Boolean(value) => duckdb::types::Value::Boolean(*value),
            })
            .collect::<Vec<_>>();
        parameters.push(duckdb::types::Value::BigInt(last_rid));
        let sql = format!(
            "INSERT INTO {} SELECT * FROM ({}) AS {} WHERE {} > ?",
            quote_ident(output_table),
            plan.sql,
            quote_ident("_cellx_incremental"),
            quote_ident("_rid")
        );
        self.conn
            .execute(&sql, params_from_iter(parameters.iter()))?;
        self.touch(output_table);
        let table = self.table_info(output_table)?;
        let signature = self.source_signature(&pipeline.source_table, source_watermark)?;
        Ok(IncrementalRun {
            table,
            watermark: source_watermark,
            signature,
            full: false,
        })
    }

    /// Runs a query that returns one value.
    pub fn scalar(&self, sql: &str, params: &[duckdb::types::Value]) -> Result<Scalar> {
        let mut stmt = self.conn.prepare(sql)?;
        let mut rows = stmt.query(params_from_iter(params.iter()))?;
        match rows.next()? {
            Some(row) => Ok(from_duckdb(row.get::<_, duckdb::types::Value>(0)?)),
            None => Ok(Scalar::Empty),
        }
    }

    /// Runs a query and returns column names plus up to `max_rows` rows.
    pub fn rows(
        &self,
        sql: &str,
        params: &[duckdb::types::Value],
        max_rows: usize,
    ) -> Result<(Vec<String>, Vec<Vec<Scalar>>, bool)> {
        self.rows_with_limits(sql, params, max_rows, usize::MAX)
    }

    /// Runs a query with both row and cell budgets. The column count is checked
    /// before any row values are materialized, bounding wide query results too.
    pub fn rows_with_limits(
        &self,
        sql: &str,
        params: &[duckdb::types::Value],
        max_rows: usize,
        max_cells: usize,
    ) -> Result<(Vec<String>, Vec<Vec<Scalar>>, bool)> {
        let mut stmt = self.conn.prepare(sql)?;
        let mut rows = stmt.query(params_from_iter(params.iter()))?;
        let names = rows.as_ref().map(|s| s.column_names()).unwrap_or_default();
        let width = names.len();
        if width > max_cells {
            return Ok((names, Vec::new(), true));
        }
        let cell_limited_rows = if width == 0 {
            max_rows
        } else {
            max_cells / width
        };
        let row_limit = max_rows.min(cell_limited_rows);
        let mut out = Vec::new();
        let mut truncated = false;
        while let Some(row) = rows.next()? {
            if out.len() == row_limit {
                truncated = true;
                break;
            }
            let mut values = Vec::with_capacity(width);
            for i in 0..width {
                values.push(from_duckdb(row.get::<_, duckdb::types::Value>(i)?));
            }
            out.push(values);
        }
        Ok((names, out, truncated))
    }

    /// Rejects anything that is not a single read-only SELECT over CellX tables
    /// (`sql_guard`, design 4.1). Used by `DQUERY`, the SQL panel and AI answers.
    pub fn validate_user_select(&self, sql: &str) -> Result<()> {
        self.analyze_user_select(sql).map(|_| ())
    }

    /// The read-only check of a user SELECT and the data sheets it reads.
    ///
    /// DuckDB's own parser does the work: `json_serialize_sql` only accepts
    /// SELECT statements, and `sql_guard` walks its output.
    pub fn analyze_user_select(&self, sql: &str) -> Result<sql_guard::SqlAnalysis> {
        let statement = sql_guard::trim_statement(sql)?;
        let json: String =
            self.conn
                .query_row("SELECT json_serialize_sql(?::VARCHAR)", [statement], |r| {
                    r.get(0)
                })?;
        sql_guard::analyze_json(&json, |name| self.canonical_table(name))
    }

    /// A checked user SELECT ready to run: its analysis, the query that runs
    /// it (the statement wrapped unchanged, without a data sheet's internal
    /// row id `_rid` that `SELECT *` carries) and its result columns.
    pub fn prepare_user_select(
        &self,
        sql: &str,
    ) -> Result<(sql_guard::SqlAnalysis, String, Vec<ColumnInfo>)> {
        let analysis = self.analyze_user_select(sql)?;
        let statement = sql_guard::trim_statement(sql)?;
        let inner = format!("SELECT * FROM (\n{statement}\n) AS _q");
        let mut stmt = self.conn.prepare(&format!("DESCRIBE {inner}"))?;
        let mut columns = stmt
            .query_map([], |r| {
                let name: String = r.get(0)?;
                let sql_type: String = r.get(1)?;
                Ok(ColumnInfo {
                    kind: ColumnKind::from_duckdb_type(&sql_type),
                    name,
                    sql_type,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let had_rid = columns.iter().any(|c| c.name.eq_ignore_ascii_case("_rid"));
        columns.retain(|c| !c.name.eq_ignore_ascii_case("_rid"));
        if columns.is_empty() {
            return Err(CellxError::UnsafeSql("결과 열이 없습니다".into()));
        }
        let query = if had_rid {
            format!("SELECT * EXCLUDE (_rid) FROM (\n{statement}\n) AS _q")
        } else {
            inner
        };
        Ok((analysis, query, columns))
    }

    /// The first `limit` rows of a user SELECT, without making a data sheet.
    /// A monitored job (progress, cancel); it runs inside a `READ ONLY`
    /// transaction as a second line of defence after the check.
    pub fn preview_user_select(&mut self, sql: &str, limit: usize) -> Result<SqlPreview> {
        let started = std::time::Instant::now();
        let (_, query, columns) = self.prepare_user_select(sql)?;
        let limited = format!("{query} LIMIT {}", limit.saturating_add(1));
        self.monitored(|store| {
            store.monitor.set_phase(JobPhase::Querying);
            store.conn.execute_batch("BEGIN TRANSACTION READ ONLY")?;
            let result = store.rows(&limited, &[], limit);
            let _ = store.conn.execute_batch("ROLLBACK");
            let (_, rows, truncated) = result?;
            Ok(SqlPreview {
                columns,
                rows,
                truncated,
                elapsed_ms: started.elapsed().as_millis() as u64,
            })
        })
    }

    /// DuckDB function names for SQL completion: scalar, aggregate and macro
    /// functions the guard allows (`sql_guard::is_forbidden_function`),
    /// internal ones (`__…`) left out, sorted.
    pub fn sql_function_names(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT function_name FROM duckdb_functions()
             WHERE function_type IN ('scalar', 'aggregate', 'macro')
               AND NOT starts_with(function_name, '__')
               AND regexp_matches(function_name, '^[A-Za-z_][A-Za-z0-9_]*$')
             ORDER BY 1",
        )?;
        let names = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(names
            .into_iter()
            .filter(|n| !crate::sql_guard::is_forbidden_function(n))
            .collect())
    }

    /// One page of a data sheet for the grid, with optional sort and filters.
    /// A sorted or filtered page is a monitored job: its count, its top-N sort
    /// or the saved row order (seconds on a very large table) report progress
    /// and can be cancelled.
    pub fn page(
        &mut self,
        table: &str,
        offset: u64,
        limit: u64,
        sort: Option<&Sort>,
        filters: &[ColumnFilter],
    ) -> Result<Page> {
        if sort.is_none() && filters.iter().all(|f| f.criterion.trim().is_empty()) {
            return self.page_inner(table, offset, limit, sort, filters);
        }
        self.monitored(|store| {
            store.monitor.set_phase(JobPhase::Querying);
            store.page_inner(table, offset, limit, sort, filters)
        })
    }

    /// The `WHERE` (empty when nothing is filtered) and `ORDER BY` clauses of
    /// a grid's sort and filters, with the filter parameters. Rows keep their
    /// table order (`_rid`) when unsorted and among equal sort values.
    pub(crate) fn view_clauses(
        &mut self,
        table: &str,
        sort: Option<&Sort>,
        filters: &[ColumnFilter],
    ) -> Result<(String, String, Vec<duckdb::types::Value>)> {
        let mut where_sql = Vec::new();
        let mut params = Vec::new();
        for f in filters {
            if f.criterion.trim().is_empty() {
                continue;
            }
            let col = self.column(table, &f.column)?;
            let (sql, mut p) =
                crate::criteria::criterion_sql(&col, &Scalar::Text(f.criterion.clone()));
            where_sql.push(sql);
            params.append(&mut p);
        }
        let where_clause = if where_sql.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", where_sql.join(" AND "))
        };
        let order = match sort {
            Some(s) => {
                let col = self.column(table, &s.column)?;
                format!(
                    "ORDER BY {} {} NULLS LAST, _rid",
                    quote_ident(&col.name),
                    if s.descending { "DESC" } else { "ASC" }
                )
            }
            None => "ORDER BY _rid".to_string(),
        };
        Ok((where_clause, order, params))
    }

    fn page_inner(
        &mut self,
        table: &str,
        offset: u64,
        limit: u64,
        sort: Option<&Sort>,
        filters: &[ColumnFilter],
    ) -> Result<Page> {
        let info = self.table_info(table)?;
        let limit = limit.min(MAX_PAGE_SIZE);
        let (where_clause, order, mut params) = self.view_clauses(table, sort, filters)?;
        let cols: Vec<String> = info.columns.iter().map(|c| quote_ident(&c.name)).collect();
        let t = quote_ident(table);
        let plain = sort.is_none() && where_clause.is_empty();
        // Everything that decides which rows match and in what order.
        let key = format!(
            "{}\u{1}{}\u{1}{}\u{1}{}\u{1}{:?}",
            info.name,
            self.version(&info.name),
            where_clause,
            order,
            params
        );
        let total = if plain {
            info.rows
        } else if let Some(n) = self
            .page_count
            .as_ref()
            .filter(|c| c.key == key)
            .map(|c| c.total)
        {
            n
        } else {
            // A cancel that arrived between queries is caught here, not lost.
            self.monitor.check()?;
            let n =
                match self.scalar(&format!("SELECT count(*) FROM {t} {where_clause}"), &params)? {
                    Scalar::Number(n) => n as u64,
                    _ => 0,
                };
            self.page_count = Some(CachedCount {
                key: key.clone(),
                total: n,
                deps: ViewDeps::new(&info.name, sort, filters),
            });
            n
        };
        let deep = !plain && offset.saturating_add(limit) > TOP_N_ROWS;
        let sql = if deep {
            if self.page_view.as_ref().map(|v| v.key.as_str()) != Some(key.as_str()) {
                self.page_view = None;
                let view = quote_ident(PAGE_VIEW_TABLE);
                // Insertion order is kept, so the temp table's rowid is the position.
                // A whole-table sort (7 s at 100 million rows): reported and cancellable.
                let sql = format!("CREATE OR REPLACE TEMP TABLE {view} AS SELECT _rid FROM {t} {where_clause} {order}");
                self.monitor.check()?;
                self.monitor.set_phase(JobPhase::Querying);
                self.conn.execute(&sql, params_from_iter(params.iter()))?;
                self.page_view = Some(PageView {
                    key: key.clone(),
                    total,
                    deps: ViewDeps::new(&info.name, sort, filters),
                });
            }
            let total = self.page_view.as_ref().map(|v| v.total).unwrap_or(total);
            let end = offset.saturating_add(limit).min(total);
            params.clear();
            format!(
                "SELECT t._rid, {cols} FROM (SELECT rowid AS pos, _rid FROM {view} WHERE rowid >= {offset} AND rowid < {end}) v \
                 JOIN {t} t ON t._rid = v._rid ORDER BY v.pos",
                cols = cols.iter().map(|c| format!("t.{c}")).collect::<Vec<_>>().join(", "),
                view = quote_ident(PAGE_VIEW_TABLE),
            )
        } else {
            format!(
                "SELECT _rid, {cols} FROM {t} {where_clause} {order} LIMIT {limit} OFFSET {offset}",
                cols = cols.join(", "),
            )
        };
        if !plain {
            self.monitor.check()?;
        }
        let (_, rows, _) = self.rows(&sql, &params, limit as usize)?;
        let mut row_ids = Vec::with_capacity(rows.len());
        let mut data = Vec::with_capacity(rows.len());
        for mut r in rows {
            let rid = match r.remove(0) {
                Scalar::Number(n) => n as i64,
                _ => 0,
            };
            row_ids.push(rid);
            data.push(r);
        }
        Ok(Page {
            columns: info.columns.iter().map(|c| c.name.clone()).collect(),
            row_ids,
            rows: data,
            total,
        })
    }

    /// Reads the next page in a deterministic sorted order without OFFSET.
    /// NULL sort values are always last; equal values are ordered by stable _rid.
    pub fn page_after_sort(
        &mut self,
        table: &str,
        cursor: Option<&SortCursor>,
        limit: u64,
        sort: &Sort,
        filters: &[ColumnFilter],
    ) -> Result<KeysetPage> {
        let info = self.table_info(table)?;
        let sort_column = self.column(table, &sort.column)?;
        let limit = limit.clamp(1, MAX_PAGE_SIZE);
        let mut where_sql = Vec::new();
        let mut params = Vec::new();
        for filter in filters {
            if filter.criterion.trim().is_empty() {
                continue;
            }
            let column = self.column(table, &filter.column)?;
            let (sql, mut values) =
                crate::criteria::criterion_sql(&column, &Scalar::Text(filter.criterion.clone()));
            where_sql.push(sql);
            params.append(&mut values);
        }
        let filter_clause = if where_sql.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", where_sql.join(" AND "))
        };
        let key = format!(
            "{}\u{1}{}\u{1}{}\u{1}{}\u{1}{:?}",
            info.name,
            self.version(&info.name),
            filter_clause,
            format!(
                "ORDER BY {} {} NULLS LAST, _rid",
                quote_ident(&sort_column.name),
                if sort.descending { "DESC" } else { "ASC" }
            ),
            params
        );
        use std::hash::{Hash, Hasher};
        let mut query_hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut query_hasher);
        let query_id = format!("{:016x}", query_hasher.finish());
        if let Some(cursor) = cursor {
            if cursor.query_id != query_id {
                return Err(CellxError::Bridge(
                    "정렬 또는 필터가 변경된 페이지 커서입니다".into(),
                ));
            }
        }
        let total = if let Some(count) = self
            .page_count
            .as_ref()
            .filter(|c| c.key == key)
            .map(|c| c.total)
        {
            count
        } else {
            let count = match self.scalar(
                &format!(
                    "SELECT count(*) FROM {} {}",
                    quote_ident(table),
                    filter_clause
                ),
                &params,
            )? {
                Scalar::Number(value) if value.is_finite() && value >= 0.0 => value as u64,
                _ => 0,
            };
            self.page_count = Some(CachedCount {
                key,
                total: count,
                deps: ViewDeps::new(&info.name, Some(sort), filters),
            });
            count
        };

        let sort_expr = quote_ident(&sort_column.name);
        let mut page_params = params;
        let cursor_clause = match cursor {
            Some(c) if c.value.is_none() => {
                page_params.push(duckdb::types::Value::BigInt(c.rid));
                let base = if filter_clause.is_empty() {
                    "WHERE".to_string()
                } else {
                    format!("{filter_clause} AND")
                };
                format!("{base} {sort_expr} IS NULL AND _rid > ?")
            }
            Some(c) => {
                let value = c.value.as_ref().expect("checked above");
                let op = if sort.descending { "<" } else { ">" };
                page_params.push(duckdb::types::Value::Text(value.clone()));
                page_params.push(duckdb::types::Value::Text(value.clone()));
                page_params.push(duckdb::types::Value::BigInt(c.rid));
                let base = if filter_clause.is_empty() {
                    "WHERE".to_string()
                } else {
                    format!("{filter_clause} AND")
                };
                format!("{base} ({sort_expr} {op} TRY_CAST(? AS {}) OR {sort_expr} IS NULL OR ({sort_expr} = TRY_CAST(? AS {}) AND _rid > ?))",
                    sort_column.sql_type, sort_column.sql_type)
            }
            None => filter_clause.clone(),
        };
        let columns = info
            .columns
            .iter()
            .map(|column| quote_ident(&column.name))
            .collect::<Vec<_>>();
        let sql = format!(
            "SELECT _rid, CAST({sort_expr} AS VARCHAR), {} FROM {} {} ORDER BY {sort_expr} {} NULLS LAST, _rid LIMIT {}",
            columns.join(", "), quote_ident(table), cursor_clause,
            if sort.descending { "DESC" } else { "ASC" }, limit + 1
        );
        let (_, mut rows, _) = self.rows(&sql, &page_params, (limit + 1) as usize)?;
        let has_more = rows.len() as u64 > limit;
        if has_more {
            rows.pop();
        }
        let mut row_ids = Vec::with_capacity(rows.len());
        let mut data = Vec::with_capacity(rows.len());
        let mut next_cursor = None;
        for mut row in rows {
            let rid = match row.remove(0) {
                Scalar::Number(value) => value as i64,
                _ => 0,
            };
            let cursor_value = match row.remove(0) {
                Scalar::Empty => None,
                value => Some(value.display()),
            };
            row_ids.push(rid);
            data.push(row);
            next_cursor = Some(SortCursor {
                value: cursor_value,
                rid,
                query_id: query_id.clone(),
            });
        }
        if !has_more {
            next_cursor = None;
        }
        Ok(KeysetPage {
            page: Page {
                columns: info
                    .columns
                    .iter()
                    .map(|column| column.name.clone())
                    .collect(),
                row_ids,
                rows: data,
                total,
            },
            next_cursor,
        })
    }

    /// Keyset-paginated page for large tables. The cursor is the last returned
    /// stable row id; unlike OFFSET, query cost does not grow with page depth.
    /// This API intentionally uses natural row order and filters, not a mutable
    /// user sort, so inserts before the cursor cannot shift already-read rows.
    pub fn page_after_rid(
        &mut self,
        table: &str,
        after_rid: Option<i64>,
        limit: u64,
        filters: &[ColumnFilter],
    ) -> Result<Page> {
        let info = self.table_info(table)?;
        let limit = limit.clamp(1, MAX_PAGE_SIZE);
        let mut where_sql = Vec::new();
        let mut params = Vec::new();
        for filter in filters {
            if filter.criterion.trim().is_empty() {
                continue;
            }
            let column = self.column(table, &filter.column)?;
            let (sql, mut values) =
                crate::criteria::criterion_sql(&column, &Scalar::Text(filter.criterion.clone()));
            where_sql.push(sql);
            params.append(&mut values);
        }
        let filter_clause = if where_sql.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", where_sql.join(" AND "))
        };
        // Same count cache as `page`: one count per filter, not one per page.
        let key = format!(
            "{}\u{1}{}\u{1}{}\u{1}{}\u{1}{:?}",
            info.name,
            self.version(&info.name),
            filter_clause,
            "ORDER BY _rid",
            params
        );
        let total = if filter_clause.is_empty() {
            info.rows
        } else if let Some(n) = self
            .page_count
            .as_ref()
            .filter(|c| c.key == key)
            .map(|c| c.total)
        {
            n
        } else {
            let n = match self.scalar(
                &format!(
                    "SELECT count(*) FROM {} {}",
                    quote_ident(table),
                    filter_clause
                ),
                &params,
            )? {
                Scalar::Number(value) if value.is_finite() && value >= 0.0 => value as u64,
                _ => 0,
            };
            self.page_count = Some(CachedCount {
                key,
                total: n,
                deps: ViewDeps::new(&info.name, None, filters),
            });
            n
        };

        let mut page_params = params.clone();
        let cursor_clause = if let Some(cursor) = after_rid {
            page_params.push(duckdb::types::Value::BigInt(cursor));
            if filter_clause.is_empty() {
                "WHERE _rid > ?".to_string()
            } else {
                format!("{filter_clause} AND _rid > ?")
            }
        } else {
            filter_clause
        };
        let columns = info
            .columns
            .iter()
            .map(|column| quote_ident(&column.name))
            .collect::<Vec<_>>();
        let sql = format!(
            "SELECT _rid, {} FROM {} {} ORDER BY _rid LIMIT {}",
            columns.join(", "),
            quote_ident(table),
            cursor_clause,
            limit
        );
        let (_, rows, _) = self.rows(&sql, &page_params, limit as usize)?;
        let mut row_ids = Vec::with_capacity(rows.len());
        let mut data = Vec::with_capacity(rows.len());
        for mut row in rows {
            let rid = match row.remove(0) {
                Scalar::Number(value) => value as i64,
                _ => 0,
            };
            row_ids.push(rid);
            data.push(row);
        }
        Ok(Page {
            columns: info
                .columns
                .iter()
                .map(|column| column.name.clone())
                .collect(),
            row_ids,
            rows: data,
            total,
        })
    }

    /// Edits one cell of a data sheet in place, keyed by `_rid`.
    pub fn update_cell(&mut self, table: &str, rid: i64, column: &str, text: &str) -> Result<()> {
        let col = self.column(table, column)?;
        // Refuse text that does not fit the column type instead of silently storing NULL.
        if !text.trim().is_empty() {
            let fits = self.scalar(
                &format!("SELECT TRY_CAST(? AS {}) IS NOT NULL", col.sql_type),
                &[duckdb::types::Value::Text(text.to_string())],
            )?;
            if fits != Scalar::Bool(true) {
                return Err(CellxError::Bridge(format!(
                    "'{text}'은(는) {} 열({})에 넣을 수 없습니다",
                    col.name, col.sql_type
                )));
            }
        }
        let sql = format!(
            "UPDATE {t} SET {c} = TRY_CAST(? AS {ty}) WHERE _rid = ?",
            t = quote_ident(table),
            c = quote_ident(&col.name),
            ty = col.sql_type
        );
        self.conn.execute(
            &sql,
            [
                duckdb::types::Value::Text(text.to_string()),
                duckdb::types::Value::BigInt(rid),
            ],
        )?;
        let old = self.version(&col_table(self, table));
        self.touch(table);
        let canonical = col_table(self, table);
        let new = self.version(&canonical);
        // An edit outside the sort and filter columns keeps the grid's saved
        // order and row count (rebuilding them takes seconds on a large table).
        // Entries for other tables are unaffected (their keys hold their own version).
        if let Some(view) = self.page_view.as_mut() {
            if view.deps.table.eq_ignore_ascii_case(&canonical)
                && !view
                    .deps
                    .clone()
                    .rekey(&mut view.key, &canonical, &col.name, old, new)
            {
                self.page_view = None;
            }
        }
        if let Some(count) = self.page_count.as_mut() {
            if count.deps.table.eq_ignore_ascii_case(&canonical)
                && !count
                    .deps
                    .clone()
                    .rekey(&mut count.key, &canonical, &col.name, old, new)
            {
                self.page_count = None;
            }
        }
        Ok(())
    }

    /// Writes a data sheet to CSV or Parquet. CSV output is UTF-8 with BOM for desktop spreadsheet compatibility.
    pub fn export(&self, table: &str, path: &Path) -> Result<()> {
        self.export_with_locale(table, path, "ko-KR")
    }

    /// Dates are written as ISO (2025-05-04) whatever `_locale` is: a file
    /// exported in one language must import the same way in another.
    pub fn export_with_locale(&self, table: &str, path: &Path, _locale: &str) -> Result<()> {
        self.export_with_encoding(table, path, None)
    }

    /// CSV in UTF-8 with BOM (`None`, `utf-8`), or in a legacy encoding such
    /// as `cp949` for programs that cannot read UTF-8. A character the legacy
    /// encoding cannot hold is an error, not a silent `?`.
    pub fn export_with_encoding(
        &self,
        table: &str,
        path: &Path,
        encoding: Option<&str>,
    ) -> Result<()> {
        let monitor = self.monitor.clone();
        monitor.begin();
        let result = monitor.map_err(self.export_inner(table, path, encoding, "ORDER BY _rid"));
        monitor.end();
        result
    }

    /// Writes what the grid shows of a data sheet — the rows its filters
    /// keep, in its sort order — to CSV, Parquet or an Excel workbook
    /// (`.xlsx`, split into sheets of 1,048,575 rows).
    pub fn export_view(
        &mut self,
        table: &str,
        path: &Path,
        encoding: Option<&str>,
        sort: Option<&Sort>,
        filters: &[ColumnFilter],
    ) -> Result<()> {
        self.export_view_split(
            table,
            path,
            encoding,
            sort,
            filters,
            XLSX_DATA_ROWS_PER_SHEET,
        )
    }

    pub(crate) fn export_view_split(
        &mut self,
        table: &str,
        path: &Path,
        encoding: Option<&str>,
        sort: Option<&Sort>,
        filters: &[ColumnFilter],
        rows_per_sheet: u64,
    ) -> Result<()> {
        let monitor = self.monitor.clone();
        monitor.begin();
        let result = (|| -> Result<()> {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if ext.eq_ignore_ascii_case("xlsx") {
                static XLSX_ID: AtomicU64 = AtomicU64::new(1);
                let id = XLSX_ID.fetch_add(1, Ordering::Relaxed);
                let file_name = path.file_stem().and_then(|n| n.to_str()).unwrap_or("cellx");
                let temp = path.with_file_name(format!(
                    ".{file_name}.cellx-export-{}-{id}.xlsx",
                    std::process::id()
                ));
                let written = self
                    .export_xlsx_file(table, &temp, sort, filters, rows_per_sheet.max(1))
                    .and_then(|_| self.monitor.check())
                    .and_then(|_| Self::replace_export_file(&temp, path));
                let _ = fs::remove_file(&temp);
                return written;
            }
            let (where_clause, order, params) = self.view_clauses(table, sort, filters)?;
            let view = format!("{} {order}", inline_params(&where_clause, &params)?);
            self.export_inner(table, path, encoding, &view)
        })();
        let result = monitor.map_err(result);
        monitor.end();
        result
    }

    fn export_inner(
        &self,
        table: &str,
        path: &Path,
        encoding: Option<&str>,
        view: &str,
    ) -> Result<()> {
        static EXPORT_ID: AtomicU64 = AtomicU64::new(1);
        let legacy = match encoding.map(|e| e.trim().to_ascii_lowercase()) {
            None => None,
            Some(e) if e.is_empty() || e == "auto" || e == "utf-8" || e == "utf8" => None,
            Some(e) => match TextEncoding::from_name(&e) {
                Some(TextEncoding::Legacy(enc)) => Some(enc),
                _ => return Err(CellxError::CsvEncoding(e)),
            },
        };
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("csv");
        let id = EXPORT_ID.fetch_add(1, Ordering::Relaxed);
        let file_name = path.file_stem().and_then(|n| n.to_str()).unwrap_or("cellx");
        let temp_name = format!(
            ".{file_name}.cellx-export-{}-{id}.{ext}",
            std::process::id()
        );
        let temp = path.with_file_name(temp_name);
        let utf8_temp = if legacy.is_some() && !ext.eq_ignore_ascii_case("parquet") {
            Some(path.with_file_name(format!(
                ".{file_name}.cellx-export-{}-{id}.utf8.csv",
                std::process::id()
            )))
        } else {
            None
        };

        let result = (|| -> Result<()> {
            if let (Some(enc), Some(utf8_path)) = (legacy, utf8_temp.as_deref()) {
                self.export_utf8(table, utf8_path, false, view)?;
                self.monitor.check()?;
                transcode_from_utf8(utf8_path, &temp, enc, &self.monitor)?;
            } else {
                self.export_utf8(table, &temp, true, view)?;
            }
            self.monitor.check()?;
            Self::replace_export_file(&temp, path)?;
            Ok(())
        })();

        let _ = fs::remove_file(&temp);
        if let Some(utf8_path) = utf8_temp {
            let _ = fs::remove_file(utf8_path);
        }
        result
    }

    /// Replaces an export destination only after the complete temporary file exists.
    /// On Windows, use a same-directory backup because rename does not overwrite files.
    pub fn replace_export_file(temp: &Path, destination: &Path) -> Result<()> {
        #[cfg(not(windows))]
        {
            fs::rename(temp, destination)?;
        }
        #[cfg(windows)]
        {
            if destination.exists() {
                static BACKUP_ID: AtomicU64 = AtomicU64::new(1);
                let id = BACKUP_ID.fetch_add(1, Ordering::Relaxed);
                let backup =
                    destination.with_extension(format!("cellx-backup-{}-{id}", std::process::id()));
                fs::rename(destination, &backup)?;
                if let Err(error) = fs::rename(temp, destination) {
                    let _ = fs::rename(&backup, destination);
                    return Err(error.into());
                }
                let _ = fs::remove_file(backup);
            } else {
                fs::rename(temp, destination)?;
            }
        }
        Ok(())
    }

    fn export_utf8(&self, table: &str, path: &Path, bom: bool, view: &str) -> Result<()> {
        let path_text = path
            .to_str()
            .ok_or_else(|| CellxError::InvalidName(path.display().to_string()))?;
        let is_parquet = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("parquet"));
        self.monitor.set_phase(JobPhase::Querying);
        if is_parquet {
            let escaped = path_text.replace('\'', "''");
            if let Err(error) = self.conn.execute_batch(&format!(
                "COPY (SELECT * EXCLUDE (_rid) FROM {t} {view}) TO '{escaped}' (FORMAT parquet)",
                t = quote_ident(table)
            )) {
                let _ = fs::remove_file(path);
                return Err(error.into());
            }
            return Ok(());
        }

        // DuckDB's own date and timestamp text is ISO already (2026-01-31,
        // 2026-01-31 10:20:30), keeps fractions of a second, and is about a
        // quarter faster than formatting every value through a pattern.
        // The BOM and the header go in DuckDB's PREFIX (it cannot be combined
        // with HEADER), so the file is written once, straight to its place.
        let names = self.export_column_names(table)?;
        let header = names
            .iter()
            .map(|n| csv_field(n))
            .collect::<Vec<_>>()
            .join(",");
        // DuckDB writes PREFIX and SUFFIX around the rows; with no rows the
        // file is just the header line, written here.
        let empty = self.conn.query_row(
            &format!(
                "SELECT NOT EXISTS (SELECT 1 FROM {} {view})",
                quote_ident(table)
            ),
            [],
            |r| r.get::<_, bool>(0),
        )?;
        if empty {
            fs::write(
                path,
                format!("{}{header}\n", if bom { "\u{feff}" } else { "" }),
            )?;
            return Ok(());
        }
        let bom = if bom { "\u{feff}" } else { "" };
        let prefix = format!("{bom}{header}\n").replace('\'', "''");
        let path_sql = path_text.replace('\'', "''");
        let sql = format!(
            "COPY (SELECT * EXCLUDE (_rid) FROM {t} {view}) TO '{path_sql}' (FORMAT csv, HEADER false, DELIMITER ',', PREFIX '{prefix}', SUFFIX '\n')",
            t = quote_ident(table)
        );
        if let Err(error) = self.conn.execute_batch(&sql) {
            let _ = fs::remove_file(path);
            return Err(error.into());
        }
        Ok(())
    }

    fn export_column_names(&self, table: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT * EXCLUDE (_rid) FROM {} LIMIT 0",
            quote_ident(table)
        ))?;
        stmt.execute([])?;
        Ok(stmt.column_names())
    }

    /// Runs SQL written by CellX itself (never user input).
    pub(crate) fn execute_internal(&self, sql: &str) -> Result<()> {
        self.conn.execute_batch(sql)?;
        Ok(())
    }

    pub fn checkpoint(&self) -> Result<()> {
        self.conn.execute_batch("CHECKPOINT")?;
        Ok(())
    }
}

/// Writes a filter's parameters into its SQL as literals, for `COPY`, which
/// takes no parameters. The criteria produce only numbers, text and booleans.
fn inline_params(sql: &str, params: &[duckdb::types::Value]) -> Result<String> {
    use duckdb::types::Value;
    let mut out = String::with_capacity(sql.len());
    let mut values = params.iter();
    let (mut in_string, mut in_ident) = (false, false);
    for ch in sql.chars() {
        if ch == '\'' && !in_ident {
            in_string = !in_string;
        } else if ch == '"' && !in_string {
            in_ident = !in_ident;
        }
        if ch == '?' && !in_string && !in_ident {
            let literal = match values.next() {
                Some(Value::Double(n)) if n.is_finite() => format!("CAST('{n:?}' AS DOUBLE)"),
                Some(Value::Boolean(b)) => b.to_string(),
                Some(Value::Text(t)) => format!("'{}'", t.replace('\'', "''")),
                _ => return Err(CellxError::InvalidName("filter".into())),
            };
            out.push_str(&literal);
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

/// A CSV field, quoted when it holds a comma, a quote or a line break.
fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

/// The text encoding of a CSV file.
#[derive(Clone, Copy, Debug)]
pub enum TextEncoding {
    Auto,
    Utf8,
    Utf16,
    Legacy(&'static encoding_rs::Encoding),
}

impl TextEncoding {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().replace('_', "-").as_str() {
            "auto" => Self::Auto,
            "utf-8" | "utf8" => Self::Utf8,
            "utf-16" | "utf16" => Self::Utf16,
            "cp949" | "euc-kr" | "uhc" | "ks-c-5601-1987" => Self::Legacy(encoding_rs::EUC_KR),
            "shift-jis" | "sjis" | "cp932" | "windows-31j" => Self::Legacy(encoding_rs::SHIFT_JIS),
            "gbk" | "gb2312" | "cp936" | "gb18030" => Self::Legacy(encoding_rs::GB18030),
            "big5" | "cp950" => Self::Legacy(encoding_rs::BIG5),
            "windows-1252" | "cp1252" | "latin1" | "iso-8859-1" => {
                Self::Legacy(encoding_rs::WINDOWS_1252)
            }
            _ => return None,
        })
    }

    /// The name the UI shows and passes back.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Utf8 => "utf-8",
            Self::Utf16 => "utf-16",
            Self::Legacy(e) if *e == encoding_rs::EUC_KR => "cp949",
            Self::Legacy(e) if *e == encoding_rs::SHIFT_JIS => "shift_jis",
            Self::Legacy(e) if *e == encoding_rs::GB18030 || *e == encoding_rs::GBK => "gbk",
            Self::Legacy(e) if *e == encoding_rs::BIG5 => "big5",
            Self::Legacy(_) => "windows-1252",
        }
    }
}

/// What the import dialog shows of a file before it is imported.
#[derive(Clone, Debug, Serialize)]
pub struct FilePreview {
    /// The encoding the lines were read with (see `TextEncoding::name`).
    pub encoding: String,
    pub lines: Vec<String>,
}

/// Guesses the encoding of the start of a file: a BOM, else UTF-8 when it is
/// valid, else the legacy encoding whose script best fits the text, the UI
/// language's own first on a tie.
/// One file of [`DataStore::import_combined`], with the choices its import dialog made.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CombineSource {
    pub path: String,
    /// CSV text encoding; `None` detects it.
    #[serde(default)]
    pub encoding: Option<String>,
    /// Worksheet of an xlsx, xls or ods file; `None` takes the first.
    #[serde(default)]
    pub sheet: Option<String>,
    #[serde(default = "combine_header_default")]
    pub header: bool,
}

fn combine_header_default() -> bool {
    true
}

/// Rows DuckDB reads to guess CSV column types before a full rescan is needed.
const CSV_TYPE_SAMPLE_ROWS: usize = 20480;

/// DuckDB's error when a CSV value does not fit the type guessed for its column.
fn is_csv_conversion_error(diagnostic: &str) -> bool {
    diagnostic.contains("conversion error") || diagnostic.contains("could not convert")
}

pub fn detect_encoding(head: &[u8], locale: &str) -> Result<TextEncoding> {
    if head.starts_with(&[0xff, 0xfe, 0x00, 0x00]) || head.starts_with(&[0x00, 0x00, 0xfe, 0xff]) {
        return Err(CellxError::CsvEncoding("UTF-32".into()));
    }
    if head.starts_with(&[0xff, 0xfe]) || head.starts_with(&[0xfe, 0xff]) {
        return Ok(TextEncoding::Utf16);
    }
    if head.starts_with(&[0xef, 0xbb, 0xbf]) || is_utf8_prefix(head) {
        return Ok(TextEncoding::Utf8);
    }
    let mut candidates = vec![legacy_encoding(locale)];
    for e in [
        encoding_rs::EUC_KR,
        encoding_rs::SHIFT_JIS,
        encoding_rs::GBK,
        encoding_rs::BIG5,
        encoding_rs::WINDOWS_1252,
    ] {
        if !candidates.contains(&e) {
            candidates.push(e);
        }
    }
    // The first candidate (the UI language's, then Korean, Japanese and the
    // Chinese ones) that reads the text mostly as its own script wins: these
    // encodings overlap (Korean bytes are valid GBK), so a prior is needed.
    // Failing that, the best fit. The import dialog's preview shows the
    // result, and the encoding can be chosen there.
    let mut best: Option<(&'static encoding_rs::Encoding, f64)> = None;
    for enc in candidates {
        let mut decoder = enc.new_decoder_without_bom_handling();
        let mut text = String::with_capacity(head.len() * 3);
        let (result, _) = decoder.decode_to_string_without_replacement(head, &mut text, false);
        if matches!(result, encoding_rs::DecoderResult::Malformed(..)) {
            continue;
        }
        // Almost any bytes are valid Windows-1252, so it only wins when no
        // multibyte encoding reads the text as its own script.
        let weight = if enc == encoding_rs::WINDOWS_1252 {
            0.5
        } else {
            1.0
        };
        let score = script_fit(enc, &text) * weight;
        if score >= 0.8 {
            return Ok(TextEncoding::Legacy(enc));
        }
        if best.is_none_or(|(_, b)| score > b) {
            best = Some((enc, score));
        }
    }
    Ok(TextEncoding::Legacy(
        best.map_or(legacy_encoding(locale), |(e, _)| e),
    ))
}

/// The share of the non-ASCII characters of `text` that belong to the
/// scripts the encoding is used for.
fn script_fit(enc: &'static encoding_rs::Encoding, text: &str) -> f64 {
    let fits = |c: char| -> bool {
        let u = c as u32;
        let cjk = (0x4E00..=0x9FFF).contains(&u)
            || (0x3000..=0x303F).contains(&u)
            || (0xFF00..=0xFFEF).contains(&u);
        if enc == encoding_rs::EUC_KR {
            // Korean text keeps to the 2,350 everyday syllables of KS X 1001
            // (both bytes 0xA1..); text in another encoding read as CP949
            // lands mostly in its rarely used extension.
            let common = || {
                let mut b = [0_u8; 4];
                let bytes = encoding_rs::EUC_KR.encode(c.encode_utf8(&mut b)).0;
                bytes.len() == 2 && bytes[0] >= 0xA1 && bytes[1] >= 0xA1
            };
            ((0xAC00..=0xD7A3).contains(&u) || (0x3130..=0x318F).contains(&u)) && common()
        } else if enc == encoding_rs::SHIFT_JIS {
            (0x3040..=0x30FF).contains(&u) || cjk
        } else if enc == encoding_rs::GBK || enc == encoding_rs::BIG5 || enc == encoding_rs::GB18030
        {
            cjk
        } else {
            (0x00A0..=0x00FF).contains(&u) || (0x2010..=0x203A).contains(&u)
        }
    };
    let (mut all, mut good) = (0usize, 0usize);
    for c in text.chars().filter(|c| !c.is_ascii()) {
        all += 1;
        if fits(c) {
            good += 1;
        }
    }
    if all == 0 {
        0.0
    } else {
        good as f64 / all as f64
    }
}

/// 64 KB of a file from its first byte that is not UTF-8.
fn non_utf8_sample(path: &Path) -> Result<Vec<u8>> {
    let mut file = std::io::BufReader::with_capacity(1 << 20, File::open(path)?);
    let mut buf = vec![0_u8; 1 << 20];
    let mut carry: Vec<u8> = Vec::new();
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(carry);
        }
        let mut chunk = std::mem::take(&mut carry);
        chunk.extend_from_slice(&buf[..n]);
        match std::str::from_utf8(&chunk) {
            Ok(_) => {}
            Err(e) if e.error_len().is_none() => carry = chunk[e.valid_up_to()..].to_vec(),
            Err(e) => {
                // Back up to the start of the line, so the sample starts cleanly.
                let at = chunk[..e.valid_up_to()]
                    .iter()
                    .rposition(|&b| b == b'\n')
                    .map_or(0, |i| i + 1);
                let mut sample = chunk[at..].to_vec();
                sample.truncate(64 * 1024);
                if sample.len() < 64 * 1024 {
                    let mut more = vec![0_u8; 64 * 1024 - sample.len()];
                    let m = file.read(&mut more)?;
                    sample.extend_from_slice(&more[..m]);
                }
                return Ok(sample);
            }
        }
    }
}

fn transcode_from_utf8(
    from: &Path,
    to: &Path,
    encoding: &'static encoding_rs::Encoding,
    monitor: &JobMonitor,
) -> Result<()> {
    let total = fs::metadata(from).map(|m| m.len()).unwrap_or(0);
    let mut done = 0_u64;
    monitor.set_bytes(0, total);
    monitor.set_phase(JobPhase::Converting);
    let mut input = std::io::BufReader::with_capacity(1 << 20, File::open(from)?);
    let mut output = std::io::BufWriter::with_capacity(1 << 20, File::create(to)?);
    let mut encoder = encoding.new_encoder();
    let mut inbuf = vec![0_u8; 1 << 20];
    let mut carry: Vec<u8> = Vec::new();
    let mut outbuf = vec![0_u8; 4 << 20];
    loop {
        monitor.check()?;
        let n = input.read(&mut inbuf)?;
        done += n as u64;
        monitor.set_bytes(done, total);
        let last = n == 0;
        let mut chunk = std::mem::take(&mut carry);
        chunk.extend_from_slice(&inbuf[..n]);
        // Keep a character cut off at the end of the chunk for the next one.
        let valid = match std::str::from_utf8(&chunk) {
            Ok(_) => chunk.len(),
            Err(e) if e.error_len().is_none() && !last => e.valid_up_to(),
            Err(_) => return Err(CellxError::CsvEncoding("UTF-8".into())),
        };
        carry = chunk[valid..].to_vec();
        let mut src = std::str::from_utf8(&chunk[..valid]).unwrap_or_default();
        loop {
            let (result, read, written) =
                encoder.encode_from_utf8_without_replacement(src, &mut outbuf, last);
            output.write_all(&outbuf[..written])?;
            src = &src[read..];
            match result {
                encoding_rs::EncoderResult::InputEmpty => break,
                encoding_rs::EncoderResult::OutputFull => {}
                encoding_rs::EncoderResult::Unmappable(c) => {
                    return Err(CellxError::TextEncoding(format!(
                        "'{c}' (U+{:04X}) 문자는 {}로 저장할 수 없습니다. UTF-8로 내보내세요",
                        c as u32,
                        TextEncoding::Legacy(encoding).name()
                    )));
                }
            }
        }
        if last {
            break;
        }
    }
    output.flush()?;
    Ok(())
}

/// The encoding Excel uses for CSV files on Windows in each UI language.
fn legacy_encoding(locale: &str) -> &'static encoding_rs::Encoding {
    let tag = locale.to_ascii_lowercase();
    if tag.starts_with("ko") {
        encoding_rs::EUC_KR // CP949 (Unified Hangul Code), a superset of EUC-KR
    } else if tag.starts_with("ja") {
        encoding_rs::SHIFT_JIS
    } else if tag == "zh-tw" || tag.starts_with("zh-hant") || tag == "zh-hk" {
        encoding_rs::BIG5
    } else if tag.starts_with("zh") {
        encoding_rs::GBK
    } else {
        encoding_rs::WINDOWS_1252
    }
}

/// Whether `bytes` is UTF-8, allowing a character cut off at the end.
fn is_utf8_prefix(bytes: &[u8]) -> bool {
    match std::str::from_utf8(bytes) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none() && bytes.len() - e.valid_up_to() < 4,
    }
}

fn transcode_to_utf8(
    from: &Path,
    to: &Path,
    encoding: &'static encoding_rs::Encoding,
    monitor: &JobMonitor,
) -> Result<()> {
    let total = fs::metadata(from).map(|m| m.len()).unwrap_or(0);
    let mut done = 0_u64;
    monitor.set_bytes(0, total);
    monitor.set_phase(JobPhase::Converting);
    let mut input = std::io::BufReader::with_capacity(1 << 20, File::open(from)?);
    let mut output = std::io::BufWriter::with_capacity(1 << 20, File::create(to)?);
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let mut inbuf = vec![0_u8; 1 << 20];
    let mut outbuf = String::with_capacity(3 << 20);
    loop {
        monitor.check()?;
        let n = input.read(&mut inbuf)?;
        done += n as u64;
        monitor.set_bytes(done, total);
        let last = n == 0;
        let mut src = &inbuf[..n];
        loop {
            outbuf.clear();
            let (result, read) =
                decoder.decode_to_string_without_replacement(src, &mut outbuf, last);
            output.write_all(outbuf.as_bytes())?;
            src = &src[read..];
            match result {
                encoding_rs::DecoderResult::InputEmpty => break,
                encoding_rs::DecoderResult::OutputFull => {
                    outbuf.reserve(outbuf.capacity());
                }
                encoding_rs::DecoderResult::Malformed(_, _) => {
                    return Err(CellxError::TextEncoding(format!(
                        "{}로 읽을 수 없는 바이트가 있습니다. 가져오기 창에서 다른 인코딩을 고르세요",
                        TextEncoding::Legacy(encoding).name()
                    )));
                }
            }
        }
        if last {
            break;
        }
    }
    output.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cancels the store's job from another thread once it reaches `phase`,
    /// returning the largest progress fraction seen before that.
    fn cancel_when(monitor: Arc<JobMonitor>, phase: JobPhase) -> std::thread::JoinHandle<f64> {
        std::thread::spawn(move || {
            let mut best = 0.0_f64;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while std::time::Instant::now() < deadline {
                let snap = monitor.snapshot();
                if let Some(f) = snap.fraction {
                    best = best.max(f);
                }
                if snap.phase == phase {
                    monitor.cancel();
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            best
        })
    }

    #[test]
    fn appending_rows_and_the_largest_key_as_a_literal() {
        let dir = std::env::temp_dir().join(format!("cellx-append-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let first = dir.join("first.csv");
        let more = dir.join("more.csv");
        fs::write(
            &first,
            "id,name,updated\n1,a,2024-01-01 10:00:00\n2,b,2024-01-02 09:30:00\n",
        )
        .unwrap();
        // Columns in another order: matched by name.
        fs::write(&more, "name,id,updated\nc,3,2024-01-03 08:00:00\n").unwrap();
        let mut store = DataStore::open_in_memory().unwrap();
        store.import_file(&first, "orders").unwrap();
        assert_eq!(
            store.max_literal("orders", "id").unwrap().as_deref(),
            Some("2")
        );
        assert_eq!(
            store.max_literal("orders", "updated").unwrap().as_deref(),
            Some("'2024-01-02 09:30:00'")
        );
        let info = store.append_file(&more, "orders", "ko-KR").unwrap();
        assert_eq!(info.rows, 3);
        assert_eq!(
            store.max_literal("orders", "id").unwrap().as_deref(),
            Some("3")
        );
        let (rid, name): (i64, String) = store
            .conn
            .query_row("SELECT _rid, name FROM orders WHERE id = 3", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((rid, name.as_str()), (3, "c"));
        assert!(!store.has_table("_cellx_append_staging"));
        store
            .create_table_from_sql("empty", "SELECT 1 AS id WHERE false")
            .unwrap();
        assert_eq!(store.max_literal("empty", "id").unwrap(), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_running_query_can_be_cancelled_and_the_store_still_works() {
        let mut store = DataStore::open_in_memory().unwrap();
        let canceller = cancel_when(store.monitor(), JobPhase::Querying);
        let result = store.create_table_from_sql(
            "huge",
            "SELECT a.range * b.range AS x FROM range(200000) a, range(200000) b",
        );
        canceller.join().unwrap();
        assert!(matches!(result, Err(CellxError::Cancelled)), "{result:?}");
        assert!(!store.has_table("huge"));
        assert!(
            !store.monitor().snapshot().cancelled
                || store.monitor().snapshot().phase == JobPhase::Idle
        );
        // The next job starts clean.
        let info = store
            .create_table_from_sql("small", "SELECT 1 AS x")
            .unwrap();
        assert_eq!(info.rows, 1);
    }

    #[test]
    fn converting_a_legacy_csv_reports_progress_and_can_be_cancelled() {
        let dir = std::env::temp_dir().join(format!("cellx-cancel-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.csv");
        let mut text = String::from("지역,금액\n");
        while text.len() < 24 << 20 {
            text.push_str("서울특별시,12345\n부산광역시,67890\n");
        }
        let (bytes, _, _) = encoding_rs::EUC_KR.encode(&text);
        fs::write(&path, &bytes).unwrap();
        drop(text);

        let mut store = DataStore::open_in_memory().unwrap();
        let monitor = store.monitor();
        // Cancel half-way through the conversion.
        let watcher = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            let mut seen = 0.0_f64;
            while std::time::Instant::now() < deadline {
                let snap = monitor.snapshot();
                if snap.phase == JobPhase::Converting {
                    if let Some(f) = snap.fraction {
                        seen = seen.max(f);
                        if f >= 0.3 {
                            monitor.cancel();
                            break;
                        }
                    }
                }
                std::thread::sleep(std::time::Duration::from_micros(200));
            }
            seen
        });
        let result = store.import_file_with_encoding(&path, "big", "ko-KR", Some("cp949"));
        let seen = watcher.join().unwrap();
        assert!(matches!(result, Err(CellxError::Cancelled)), "{result:?}");
        assert!((0.3..1.0).contains(&seen), "progress {seen}");
        assert!(!store.has_table("big"));

        let info = store
            .import_file_with_encoding(&path, "big", "ko-KR", Some("cp949"))
            .unwrap();
        assert!(info.rows > 1000);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cancelled_export_leaves_an_existing_file_alone() {
        let store = store_with_sales();
        let path = std::env::temp_dir().join(format!("cellx-keep-{}.csv", std::process::id()));
        fs::write(&path, "keep me").unwrap();
        // A cancel requested before the export starts is cleared by it, so
        // simulate the request landing mid-job: the job checks it at its
        // first step and stops before opening the destination.
        let monitor = store.monitor();
        monitor.begin();
        monitor.cancel();
        let result =
            monitor.map_err(store.export_inner("sales", &path, Some("cp949"), "ORDER BY _rid"));
        assert!(matches!(result, Err(CellxError::Cancelled)), "{result:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "keep me");
        let _ = fs::remove_file(path);
    }

    /// `cargo test -p cellx-core --release -- --ignored --nocapture csv_import_progress`
    #[test]
    #[ignore]
    fn csv_import_progress_advances() {
        let path = std::env::temp_dir().join(format!("cellx-progress-{}.csv", std::process::id()));
        {
            let mut out = std::io::BufWriter::new(File::create(&path).unwrap());
            writeln!(out, "id,region,amount,day").unwrap();
            for i in 0..3_000_000u64 {
                writeln!(
                    out,
                    "{i},region{},{}.25,2025-01-{:02}",
                    i % 17,
                    i % 1000,
                    1 + i % 28
                )
                .unwrap();
            }
        }
        let mut store = DataStore::open_in_memory().unwrap();
        let monitor = store.monitor();
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = done.clone();
        let watcher = std::thread::spawn(move || {
            let mut seen = Vec::new();
            while !flag.load(Ordering::Acquire) {
                let snap = monitor.snapshot();
                if let Some(f) = snap.fraction {
                    if seen.last() != Some(&(f * 100.0).round()) {
                        seen.push((f * 100.0).round());
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            seen
        });
        let start = std::time::Instant::now();
        let info = store.import_file(&path, "big").unwrap();
        done.store(true, Ordering::Release);
        let seen = watcher.join().unwrap();
        println!(
            "rows {} in {:?}; progress samples {:?}",
            info.rows,
            start.elapsed(),
            seen
        );
        let _ = fs::remove_file(path);
    }

    #[test]
    fn a_shared_connection_writes_tables_the_store_then_sees() {
        let mut store = store_with_sales();
        let mut worker = store.share().unwrap();
        assert_eq!(worker.database_id(), store.database_id());
        assert_ne!(
            DataStore::open_in_memory().unwrap().database_id(),
            store.database_id()
        );
        let before = store.version("sales");
        worker
            .create_table_from_sql("copy", "SELECT region FROM sales")
            .unwrap();
        store.mark_changed("copy");
        assert!(store.has_table("copy"));
        assert_eq!(store.table_info("copy").unwrap().rows, 4);
        assert_eq!(store.version("sales"), before);
        // Cancelling the worker's job does not touch the store's own queries.
        worker.monitor().cancel();
        assert_eq!(store.table_info("sales").unwrap().rows, 4);
    }

    #[test]
    fn saving_a_sorted_row_order_can_be_cancelled() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql(
                "t",
                "SELECT i AS id, hash(i) % 1000003 AS v FROM range(20000000) r(i)",
            )
            .unwrap();
        let sort = Sort {
            column: "v".into(),
            descending: false,
        };
        let canceller = cancel_when(store.monitor(), JobPhase::Querying);
        let result = store.page("t", 10_000_000, 100, Some(&sort), &[]);
        canceller.join().unwrap();
        assert!(
            matches!(result, Err(CellxError::Cancelled)),
            "{:?}",
            result.map(|p| p.total)
        );
        // The next request starts over and succeeds.
        let page = store.page("t", 10_000_000, 100, Some(&sort), &[]).unwrap();
        assert_eq!(page.rows.len(), 100);
    }

    #[test]
    fn a_sort_larger_than_the_memory_limit_spills_to_disk() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .execute_internal("SET memory_limit = '64MB'; SET threads = 1;")
            .unwrap();
        let dir: String = store
            .conn
            .query_row("SELECT current_setting('temp_directory')", [], |r| r.get(0))
            .unwrap();
        assert!(dir.contains("cellx-spill-"), "{dir}");
        store
            .create_table_from_sql(
                "t",
                "SELECT i AS id, md5(i::VARCHAR) AS s FROM range(3000000) r(i)",
            )
            .unwrap();
        let sort = Sort {
            column: "s".into(),
            descending: false,
        };
        let page = store.page("t", 1_500_000, 10, Some(&sort), &[]).unwrap();
        assert_eq!(page.rows.len(), 10);
        let path = std::path::PathBuf::from(&dir);
        drop(store);
        assert!(!path.exists(), "spill folder is removed with the store");
    }

    #[test]
    fn an_edit_outside_the_sort_and_filter_keeps_the_saved_row_order() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql("t", "SELECT i AS id, (i * 7919) % 1000 AS v, 'x' AS note, i % 2 AS g FROM range(60000) r(i)")
            .unwrap();
        store
            .create_table_from_sql("other", "SELECT 1 AS a")
            .unwrap();
        let sort = Sort {
            column: "v".into(),
            descending: false,
        };
        let filters = [ColumnFilter {
            column: "g".into(),
            criterion: "1".into(),
        }];
        let deep = store.page("t", 25_000, 5, Some(&sort), &filters).unwrap();
        let rid = deep.row_ids[0];
        let key = store.page_view.as_ref().unwrap().key.clone();

        // Another column of the same table, and another table: kept.
        store.update_cell("t", rid, "note", "edited").unwrap();
        store.update_cell("other", 1, "a", "2").unwrap();
        let view = store.page_view.as_ref().expect("order kept");
        assert_ne!(view.key, key, "moved to the new table version");
        let again = store.page("t", 25_000, 5, Some(&sort), &filters).unwrap();
        assert_eq!(again.row_ids, deep.row_ids);
        let note = again.columns.iter().position(|c| c == "note").unwrap();
        assert_eq!(again.rows[0][note], Scalar::Text("edited".into()));
        assert!(store.page_count.is_some());

        // The sort column, or a filter column: rebuilt.
        store.update_cell("t", rid, "v", "-1").unwrap();
        assert!(store.page_view.is_none() && store.page_count.is_none());
        store.page("t", 25_000, 5, Some(&sort), &filters).unwrap();
        store.update_cell("t", rid, "g", "0").unwrap();
        assert!(store.page_view.is_none());
        let after = store.page("t", 0, 50, Some(&sort), &filters).unwrap();
        assert!(!after.row_ids.contains(&rid));
    }

    #[test]
    fn deep_pages_of_a_sorted_filtered_grid_match_a_direct_sort() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql(
                "t",
                "SELECT i AS id, (i * 7919) % 1000 AS v, CASE WHEN i % 3 = 0 THEN 'a' ELSE 'b' END AS g FROM range(60000) r(i)",
            )
            .unwrap();
        let sort = Sort {
            column: "v".into(),
            descending: true,
        };
        let filters = [ColumnFilter {
            column: "g".into(),
            criterion: "b".into(),
        }];
        let ids = |p: &Page| p.rows.iter().map(|r| r[0].clone()).collect::<Vec<_>>();
        let expected = |store: &DataStore, offset: u64| {
            let (_, rows, _) = store
                .rows(
                    &format!("SELECT id FROM t WHERE g = 'b' ORDER BY v DESC NULLS LAST, _rid LIMIT 50 OFFSET {offset}"),
                    &[],
                    50,
                )
                .unwrap();
            rows.into_iter()
                .map(|mut r| r.remove(0))
                .collect::<Vec<_>>()
        };
        for offset in [0, 19_990, 25_000, 39_950] {
            let page = store.page("t", offset, 50, Some(&sort), &filters).unwrap();
            assert_eq!(page.total, 40_000);
            assert_eq!(ids(&page), expected(&store, offset), "offset {offset}");
        }
        // The last page is short.
        assert_eq!(
            store
                .page("t", 39_990, 50, Some(&sort), &filters)
                .unwrap()
                .rows
                .len(),
            10
        );

        // An edit changes the order: the saved order is rebuilt.
        let first = store.page("t", 30_000, 1, Some(&sort), &filters).unwrap();
        let rid = first.row_ids[0];
        store.update_cell("t", rid, "v", "5000").unwrap();
        let top = store.page("t", 0, 1, Some(&sort), &filters).unwrap();
        assert_eq!(top.row_ids[0], rid);
        let deep = store.page("t", 30_000, 50, Some(&sort), &filters).unwrap();
        assert_eq!(ids(&deep), expected(&store, 30_000));
        // Another sort direction is another order.
        let asc = Sort {
            column: "v".into(),
            descending: false,
        };
        let deep = store.page("t", 25_000, 5, Some(&asc), &[]).unwrap();
        let (_, rows, _) = store
            .rows(
                "SELECT id FROM t ORDER BY v ASC NULLS LAST, _rid LIMIT 5 OFFSET 25000",
                &[],
                5,
            )
            .unwrap();
        assert_eq!(
            ids(&deep),
            rows.into_iter()
                .map(|mut r| r.remove(0))
                .collect::<Vec<_>>()
        );
    }

    fn read_xlsx(path: &Path) -> Vec<(String, Vec<Vec<calamine::Data>>)> {
        use calamine::Reader;
        let mut book = calamine::open_workbook_auto(path).unwrap();
        let names = book.sheet_names().to_vec();
        names
            .into_iter()
            .map(|n| {
                let range = book.worksheet_range(&n).unwrap();
                (n, range.rows().map(|r| r.to_vec()).collect())
            })
            .collect()
    }

    fn serial(d: &calamine::Data) -> f64 {
        match d {
            calamine::Data::DateTime(x) => x.as_f64(),
            calamine::Data::Float(f) => *f,
            other => panic!("not a number: {other:?}"),
        }
    }

    #[test]
    fn xlsx_export_keeps_the_grid_filter_and_sort() {
        use calamine::Data;
        let mut store = store_with_sales();
        let path = std::env::temp_dir().join(format!("cellx-view-{}.xlsx", std::process::id()));
        let sort = Sort {
            column: "amount".into(),
            descending: true,
        };
        let filters = [ColumnFilter {
            column: "status".into(),
            criterion: "정상".into(),
        }];
        store
            .export_view("sales", &path, None, Some(&sort), &filters)
            .unwrap();
        let sheets = read_xlsx(&path);
        assert_eq!(sheets.len(), 1);
        let (name, rows) = &sheets[0];
        assert_eq!(name, "sales");
        assert_eq!(
            rows[0],
            vec![
                Data::String("region".into()),
                Data::String("amount".into()),
                Data::String("order_date".into()),
                Data::String("status".into()),
            ]
        );
        // Rows kept by the filter, largest amount first, the empty amount last.
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[1][0], Data::String("서울".into()));
        assert_eq!(rows[1][1], Data::Float(300.0));
        assert_eq!(serial(&rows[1][2]), 46091.0);
        assert!(matches!(rows[1][2], Data::DateTime(_)), "{:?}", rows[1][2]);
        assert_eq!(rows[2][1], Data::Float(100.0));
        assert_eq!(rows[3][0], Data::String("대구".into()));
        assert_eq!(rows[3][1], Data::Empty);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn xlsx_export_splits_rows_over_sheets() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql("big", "SELECT range AS n FROM range(5)")
            .unwrap();
        let path = std::env::temp_dir().join(format!("cellx-split-{}.xlsx", std::process::id()));
        store
            .export_view_split("big", &path, None, None, &[], 2)
            .unwrap();
        let sheets = read_xlsx(&path);
        let names: Vec<&str> = sheets.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["big", "big (2)", "big (3)"]);
        let values: Vec<Vec<f64>> = sheets
            .iter()
            .map(|(_, rows)| {
                assert_eq!(rows[0], vec![calamine::Data::String("n".into())]);
                rows[1..].iter().map(|r| serial(&r[0])).collect()
            })
            .collect();
        assert_eq!(values, vec![vec![0.0, 1.0], vec![2.0, 3.0], vec![4.0]]);

        // An empty result still makes a workbook with the header row.
        let filters = [ColumnFilter {
            column: "n".into(),
            criterion: ">100".into(),
        }];
        store
            .export_view_split("big", &path, None, None, &filters, 2)
            .unwrap();
        let sheets = read_xlsx(&path);
        assert_eq!(sheets.len(), 1);
        assert_eq!(sheets[0].1.len(), 1);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn xlsx_export_writes_each_kind_of_value() {
        use calamine::Data;
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql(
                "kinds",
                "SELECT * FROM (VALUES
                    (DATE '1900-01-01', TIMESTAMP '2026-03-10 12:00:00', true, ' a<b> & \"c\" ', 1.5::DOUBLE),
                    (DATE '1899-12-31', TIMESTAMP '1800-01-01 00:00:00', false, '_x0041_', 'NaN'::DOUBLE),
                    (DATE '1900-03-01', NULL, NULL, NULL, 12345678901234::BIGINT)
                 ) AS t(d, ts, ok, label, n)",
            )
            .unwrap();
        let path = std::env::temp_dir().join(format!("cellx-kinds-{}.xlsx", std::process::id()));
        store.export_view("kinds", &path, None, None, &[]).unwrap();
        let rows = read_xlsx(&path).remove(0).1;
        // Excel's serials: 1 for 1900-01-01, 61 for 1900-03-01.
        assert_eq!(serial(&rows[1][0]), 1.0);
        assert_eq!(serial(&rows[3][0]), 61.0);
        assert_eq!(serial(&rows[1][1]), 46091.5);
        // Dates Excel cannot show stay as their text.
        assert_eq!(rows[2][0], Data::String("1899-12-31".into()));
        assert_eq!(rows[2][1], Data::String("1800-01-01 00:00:00".into()));
        assert_eq!(rows[1][2], Data::Bool(true));
        assert_eq!(rows[2][2], Data::Bool(false));
        assert_eq!(rows[1][3], Data::String(" a<b> & \"c\" ".into()));
        assert_eq!(rows[2][3], Data::String("_x0041_".into()));
        assert_eq!(serial(&rows[1][4]), 1.5);
        assert_eq!(rows[2][4], Data::Empty);
        assert_eq!(serial(&rows[3][4]), 12345678901234.0);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn csv_export_of_a_view_keeps_quotes_in_the_criterion() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql("people", "SELECT * FROM (VALUES ('O''Brien?', 2), ('Kim', 1), ('O''Brien?', 3)) AS t(name, n)")
            .unwrap();
        let path = std::env::temp_dir().join(format!("cellx-view-{}.csv", std::process::id()));
        let filters = [ColumnFilter {
            column: "name".into(),
            criterion: "O'Brien~?".into(),
        }];
        let sort = Sort {
            column: "n".into(),
            descending: true,
        };
        store
            .export_view("people", &path, None, Some(&sort), &filters)
            .unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(
            text.trim_start_matches('\u{feff}'),
            "name,n\nO'Brien?,3\nO'Brien?,2\n"
        );
        let _ = fs::remove_file(path);
    }

    fn store_with_sales() -> DataStore {
        let mut s = DataStore::open_in_memory().unwrap();
        s.create_table_from_sql(
            "sales",
            "SELECT * FROM (VALUES
                ('서울', 100.0::DOUBLE, DATE '2026-01-05', '정상'),
                ('부산', 250.0, DATE '2026-02-01', '취소'),
                ('서울', 300.0, DATE '2026-03-10', '정상'),
                ('대구', NULL,  DATE '2026-03-11', '정상')
             ) AS t(region, amount, order_date, status)",
        )
        .unwrap();
        s
    }

    #[test]
    fn failed_import_does_not_replace_an_existing_data_sheet() {
        let mut store = store_with_sales();
        let path =
            std::env::temp_dir().join(format!("cellx-invalid-import-{}.csv", std::process::id()));
        fs::write(&path, b"region,amount\n\xff,not-a-number\n").unwrap();

        let result = store.import_file_with_encoding(&path, "sales", "ko-KR", Some("utf-8"));
        assert!(result.is_err(), "invalid UTF-8 input must fail");
        let info = store.table_info("sales").unwrap();
        assert_eq!(info.rows, 4, "the previous table must remain intact");
        let (_, rows, _) = store
            .rows("SELECT region FROM sales ORDER BY _rid", &[], 4)
            .unwrap();
        assert_eq!(rows[0][0], Scalar::Text("서울".into()));
        assert_eq!(rows[1][0], Scalar::Text("부산".into()));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn import_assigns_row_ids_and_types() {
        let mut s = store_with_sales();
        let info = s.table_info("sales").unwrap();
        assert_eq!(info.rows, 4);
        assert_eq!(info.columns[1].kind, ColumnKind::Number);
        assert_eq!(info.columns[2].kind, ColumnKind::Date);
    }

    #[test]
    fn data_cleaning_pipeline_fills_nulls_then_keeps_first_duplicate_key() {
        let mut store = DataStore::open_in_memory().unwrap();
        store.create_table_from_sql(
            "raw",
            "SELECT * FROM (VALUES ('a', NULL::DOUBLE), ('a', 1.0), ('b', NULL), ('b', 2.0)) AS t(region, amount)",
        ).unwrap();
        let pipeline = TransformPipeline {
            source_table: "raw".into(),
            steps: vec![
                TransformStep::FillNulls {
                    column: "amount".into(),
                    value: TransformValue::Number(0.0),
                },
                TransformStep::RemoveDuplicates {
                    columns: vec!["region".into()],
                },
            ],
        };
        let info = store.execute_transform("cleaned", &pipeline).unwrap();
        assert_eq!(info.rows, 2);
        let (_, rows, _) = store
            .rows(
                "SELECT region, amount FROM cleaned ORDER BY region",
                &[],
                10,
            )
            .unwrap();
        assert_eq!(rows[0], vec![Scalar::Text("a".into()), Scalar::Number(0.0)]);
        assert_eq!(rows[1], vec![Scalar::Text("b".into()), Scalar::Number(0.0)]);
        assert_eq!(
            store.table_info("raw").unwrap().rows,
            4,
            "source table remains unchanged"
        );
    }

    #[test]
    fn split_and_merge_steps_run_on_duckdb_with_bound_delimiters() {
        let mut store = DataStore::open_in_memory().unwrap();
        store.create_table_from_sql(
            "raw",
            "SELECT * FROM (VALUES ('Seoul | Gangnam', 'A', 1.0), ('Busan', NULL, 2.0), ('x''y | z', 'C', 3.0)) AS t(place, code, amount)",
        ).unwrap();
        let pipeline = TransformPipeline {
            source_table: "raw".into(),
            steps: vec![
                TransformStep::Filter {
                    predicate: crate::transform::FilterExpr::Compare {
                        column: "amount".into(),
                        operator: crate::transform::CompareOperator::GreaterThan,
                        value: TransformValue::Number(0.0),
                    },
                },
                TransformStep::SplitColumn {
                    column: "place".into(),
                    delimiter: "|".into(),
                    output_columns: vec!["city".into(), "district".into()],
                    trim: true,
                },
                TransformStep::MergeColumns {
                    columns: vec!["city".into(), "code".into()],
                    as_name: "skipped".into(),
                    separator: "-".into(),
                    skip_nulls: true,
                },
                TransformStep::MergeColumns {
                    columns: vec!["city".into(), "code".into()],
                    as_name: "strict".into(),
                    separator: "-".into(),
                    skip_nulls: false,
                },
            ],
        };
        store.execute_transform("out", &pipeline).unwrap();
        let (_, rows, _) = store
            .rows(
                "SELECT city, district, skipped, strict FROM out ORDER BY amount",
                &[],
                10,
            )
            .unwrap();
        let text = |v: &str| Scalar::Text(v.into());
        assert_eq!(
            rows[0],
            vec![
                text("Seoul"),
                text("Gangnam"),
                text("Seoul-A"),
                text("Seoul-A")
            ]
        );
        assert_eq!(
            rows[1],
            vec![text("Busan"), Scalar::Empty, text("Busan"), Scalar::Empty]
        );
        assert_eq!(
            rows[2],
            vec![text("x'y"), text("z"), text("x'y-C"), text("x'y-C")]
        );
    }

    #[test]
    fn steps_run_in_any_order_and_repeat() {
        // The step list can put a filter after a grouping (like HAVING) and
        // use one kind of step twice; each step works on the one before it.
        use crate::transform::{
            AggregateFunction, AggregateSpec, CompareOperator, FilterExpr, TransformValue,
        };
        let mut store = DataStore::open_in_memory().unwrap();
        store.create_table_from_sql(
            "sales",
            "SELECT * FROM (VALUES ('Seoul-N', 10.0), ('Seoul_S', 20.0), ('Busan-1', 5.0), ('Daegu', 1.0)) AS t(place, amount)",
        ).unwrap();
        let replace = |find: &str| TransformStep::ReplaceText {
            column: "place".into(),
            find: find.into(),
            replace: "|".into(),
        };
        let pipeline = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![
                replace("-"),
                replace("_"),
                TransformStep::SplitColumn {
                    column: "place".into(),
                    delimiter: "|".into(),
                    output_columns: vec!["city".into(), "part".into()],
                    trim: true,
                },
                TransformStep::GroupBy {
                    columns: vec!["city".into()],
                    aggregates: vec![AggregateSpec {
                        function: AggregateFunction::Sum,
                        column: Some("amount".into()),
                        as_name: "total".into(),
                    }],
                },
                TransformStep::Filter {
                    predicate: FilterExpr::Compare {
                        column: "total".into(),
                        operator: CompareOperator::GreaterThan,
                        value: TransformValue::Number(2.0),
                    },
                },
                TransformStep::SelectColumns {
                    columns: vec!["total".into(), "city".into()],
                },
            ],
        };
        let info = store.execute_transform("by_city", &pipeline).unwrap();
        assert_eq!(
            info.columns
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            vec!["total", "city"]
        );
        let (_, rows, _) = store
            .rows("SELECT city, total FROM by_city ORDER BY city", &[], 10)
            .unwrap();
        assert_eq!(
            rows,
            vec![
                vec![Scalar::Text("Busan".into()), Scalar::Number(5.0)],
                vec![Scalar::Text("Seoul".into()), Scalar::Number(30.0)],
            ]
        );
    }

    #[test]
    fn unpivot_turns_month_columns_into_rows_for_grouping() {
        use crate::transform::{AggregateFunction, AggregateSpec};
        let mut store = DataStore::open_in_memory().unwrap();
        store.create_table_from_sql(
            "wide",
            "SELECT * FROM (VALUES ('Seoul', 10.0, 20.0, 1), ('Busan', NULL, 5.5, 2), ('Daegu', 3.0, NULL, 3)) AS t(region, \"1월\", \"2월\", code)",
        ).unwrap();
        let unpivot = TransformStep::UnpivotColumns {
            columns: vec!["1월".into(), "2월".into()],
            name_column: "month".into(),
            value_column: "amount".into(),
            keep_nulls: false,
        };
        let pipeline = TransformPipeline {
            source_table: "wide".into(),
            steps: vec![unpivot.clone()],
        };
        let info = store.execute_transform("long", &pipeline).unwrap();
        assert_eq!(info.rows, 4, "NULL values are dropped");
        assert_eq!(
            info.columns
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            vec!["region", "code", "month", "amount"]
        );
        let (_, rows, _) = store
            .rows(
                "SELECT _rid, region, month, amount FROM long ORDER BY _rid",
                &[],
                10,
            )
            .unwrap();
        let text = |v: &str| Scalar::Text(v.into());
        assert_eq!(
            rows,
            vec![
                vec![
                    Scalar::Number(1.0),
                    text("Seoul"),
                    text("1월"),
                    Scalar::Number(10.0)
                ],
                vec![
                    Scalar::Number(2.0),
                    text("Seoul"),
                    text("2월"),
                    Scalar::Number(20.0)
                ],
                vec![
                    Scalar::Number(3.0),
                    text("Busan"),
                    text("2월"),
                    Scalar::Number(5.5)
                ],
                vec![
                    Scalar::Number(4.0),
                    text("Daegu"),
                    text("1월"),
                    Scalar::Number(3.0)
                ],
            ]
        );

        let keep = TransformPipeline {
            source_table: "wide".into(),
            steps: vec![TransformStep::UnpivotColumns {
                columns: vec!["1월".into(), "2월".into()],
                name_column: "month".into(),
                value_column: "amount".into(),
                keep_nulls: true,
            }],
        };
        assert_eq!(store.execute_transform("long_all", &keep).unwrap().rows, 6);

        let grouped = TransformPipeline {
            source_table: "wide".into(),
            steps: vec![
                unpivot.clone(),
                TransformStep::GroupBy {
                    columns: vec!["month".into()],
                    aggregates: vec![AggregateSpec {
                        function: AggregateFunction::Sum,
                        column: Some("amount".into()),
                        as_name: "total".into(),
                    }],
                },
            ],
        };
        store.execute_transform("by_month", &grouped).unwrap();
        let (_, rows, _) = store
            .rows("SELECT month, total FROM by_month ORDER BY month", &[], 10)
            .unwrap();
        assert_eq!(
            rows,
            vec![
                vec![text("1월"), Scalar::Number(13.0)],
                vec![text("2월"), Scalar::Number(25.5)]
            ]
        );

        let error = store
            .execute_transform_incremental("long_inc", &pipeline, None, None)
            .unwrap_err();
        assert!(error.to_string().contains("열 피벗 해제"));
    }

    #[test]
    fn unpivot_mixed_text_and_number_columns_gives_text_values() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql(
                "mixed",
                "SELECT * FROM (VALUES ('a', 1.5, 'x'), ('b', 2.0, NULL)) AS t(id, num, label)",
            )
            .unwrap();
        let pipeline = TransformPipeline {
            source_table: "mixed".into(),
            steps: vec![TransformStep::UnpivotColumns {
                columns: vec!["num".into(), "label".into()],
                name_column: "field".into(),
                value_column: "value".into(),
                keep_nulls: false,
            }],
        };
        store.execute_transform("mixed_long", &pipeline).unwrap();
        let (_, rows, _) = store
            .rows(
                "SELECT id, field, value FROM mixed_long ORDER BY _rid",
                &[],
                10,
            )
            .unwrap();
        let text = |v: &str| Scalar::Text(v.into());
        assert_eq!(
            rows,
            vec![
                vec![text("a"), text("num"), text("1.5")],
                vec![text("a"), text("label"), text("x")],
                vec![text("b"), text("num"), text("2.0")],
            ]
        );
    }

    #[test]
    fn date_part_reads_dates_timestamps_and_date_text() {
        use crate::transform::DatePartKind;
        let mut store = DataStore::open_in_memory().unwrap();
        store.create_table_from_sql(
            "events",
            "SELECT * FROM (VALUES (DATE '2025-03-09', TIMESTAMP '2025-12-31 23:15:00', '2024-02-29'), (NULL, NULL, 'not a date')) AS t(d, ts, txt)",
        ).unwrap();
        let part = |column: &str, part: DatePartKind, as_name: &str| TransformStep::DatePart {
            column: column.into(),
            part,
            as_name: as_name.into(),
        };
        let pipeline = TransformPipeline {
            source_table: "events".into(),
            steps: vec![
                part("d", DatePartKind::Year, "year"),
                part("d", DatePartKind::Quarter, "quarter"),
                part("d", DatePartKind::Month, "month"),
                part("d", DatePartKind::Day, "day"),
                part("d", DatePartKind::Weekday, "weekday"),
                part("ts", DatePartKind::IsoWeek, "week"),
                part("ts", DatePartKind::Hour, "hour"),
                part("txt", DatePartKind::YearMonth, "ym"),
            ],
        };
        store.execute_transform("parts", &pipeline).unwrap();
        let (_, rows, _) = store
            .rows("SELECT year, quarter, month, day, weekday, week, hour, ym FROM parts ORDER BY _rid", &[], 10)
            .unwrap();
        let n = |v: f64| Scalar::Number(v);
        // 2025-03-09 is a Sunday (Excel WEEKDAY 1); 2025-12-31 is in ISO week 1 of 2026.
        assert_eq!(
            rows[0],
            vec![
                n(2025.0),
                n(1.0),
                n(3.0),
                n(9.0),
                n(1.0),
                n(1.0),
                n(23.0),
                Scalar::Text("2024-02".into())
            ]
        );
        assert!(
            rows[1].iter().all(|value| *value == Scalar::Empty),
            "{:?}",
            rows[1]
        );
        // A row-preserving step, so it may run incrementally.
        assert!(store
            .execute_transform_incremental("parts_inc", &pipeline, None, None)
            .is_ok());
    }

    #[test]
    fn cast_column_fails_on_bad_values_unless_they_become_null() {
        use crate::transform::CastType;
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql(
                "raw",
                "SELECT * FROM (VALUES ('1.5'), ('N/A'), (NULL), ('42')) AS t(amount)",
            )
            .unwrap();
        let cast = |invalid_to_null| TransformPipeline {
            source_table: "raw".into(),
            steps: vec![TransformStep::CastColumn {
                column: "amount".into(),
                target: CastType::Double,
                invalid_to_null,
            }],
        };
        assert!(store.execute_transform("strict", &cast(false)).is_err());
        store.execute_transform("lenient", &cast(true)).unwrap();
        let (_, rows, _) = store
            .rows("SELECT amount FROM lenient ORDER BY _rid", &[], 10)
            .unwrap();
        assert_eq!(
            rows,
            vec![
                vec![Scalar::Number(1.5)],
                vec![Scalar::Empty],
                vec![Scalar::Empty],
                vec![Scalar::Number(42.0)],
            ]
        );
        // Row by row, so it may run incrementally.
        assert!(store
            .execute_transform_incremental("lenient_inc", &cast(true), None, None)
            .is_ok());
        // Older saved pipelines have no `invalid_to_null` and keep failing on bad values.
        let saved: TransformStep =
            serde_json::from_str(r#"{"type":"cast_column","column":"amount","target":"double"}"#)
                .unwrap();
        assert_eq!(
            saved,
            TransformStep::CastColumn {
                column: "amount".into(),
                target: CastType::Double,
                invalid_to_null: false
            }
        );
    }

    #[test]
    fn change_case_matches_excel_upper_lower_and_proper() {
        use crate::transform::LetterCase;
        let mut store = DataStore::open_in_memory().unwrap();
        store.create_table_from_sql(
            "people",
            "SELECT * FROM (VALUES ('kim MIN-SU'), ('o''neil 2nd-floor'), ('76BudGet'), ('this is a TITLE'), ('서울 seoul'), (''), (NULL)) AS t(name)",
        ).unwrap();
        let mut run = |case| {
            let pipeline = TransformPipeline {
                source_table: "people".into(),
                steps: vec![TransformStep::ChangeCase {
                    column: "NAME".into(),
                    case,
                }],
            };
            store.execute_transform("out", &pipeline).unwrap();
            let (_, rows, _) = store
                .rows("SELECT name FROM out ORDER BY _rid", &[], 10)
                .unwrap();
            rows.into_iter()
                .map(|row| match &row[0] {
                    Scalar::Text(text) => text.clone(),
                    Scalar::Empty => "(null)".into(),
                    other => format!("{other:?}"),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            run(LetterCase::Upper),
            vec![
                "KIM MIN-SU",
                "O'NEIL 2ND-FLOOR",
                "76BUDGET",
                "THIS IS A TITLE",
                "서울 SEOUL",
                "",
                "(null)"
            ]
        );
        assert_eq!(
            run(LetterCase::Lower),
            vec![
                "kim min-su",
                "o'neil 2nd-floor",
                "76budget",
                "this is a title",
                "서울 seoul",
                "",
                "(null)"
            ]
        );
        // Excel PROPER examples: "this is a TITLE" -> "This Is A Title",
        // "2-way street" -> "2-Way Street", "76BudGet" -> "76Budget".
        assert_eq!(
            run(LetterCase::Proper),
            vec![
                "Kim Min-Su",
                "O'Neil 2Nd-Floor",
                "76Budget",
                "This Is A Title",
                "서울 Seoul",
                "",
                "(null)"
            ]
        );
        let saved: TransformStep =
            serde_json::from_str(r#"{"type":"change_case","column":"name","case":"proper"}"#)
                .unwrap();
        assert_eq!(
            saved,
            TransformStep::ChangeCase {
                column: "name".into(),
                case: LetterCase::Proper
            }
        );
        // Row by row, so it may run incrementally.
        let pipeline = TransformPipeline {
            source_table: "people".into(),
            steps: vec![TransformStep::ChangeCase {
                column: "name".into(),
                case: LetterCase::Upper,
            }],
        };
        assert!(store
            .execute_transform_incremental("people_inc", &pipeline, None, None)
            .is_ok());
    }

    #[test]
    fn fill_down_and_up_copy_the_nearest_value_in_row_order() {
        use crate::transform::{CompareOperator, FilterExpr};
        let mut store = DataStore::open_in_memory().unwrap();
        // A report with group labels only on each group's first row.
        store.create_table_from_sql(
            "report",
            "SELECT * FROM (VALUES (NULL, NULL, 0), ('서울', 'A', 1), (NULL, NULL, 2), (NULL, 'B', 3), ('부산', NULL, 4), (NULL, NULL, 5)) AS t(region, team, n)",
        ).unwrap();
        let mut run = |up: bool| {
            let pipeline = TransformPipeline {
                source_table: "report".into(),
                steps: vec![
                    // A filter in front binds a parameter; rows keep their order.
                    TransformStep::Filter {
                        predicate: FilterExpr::Compare {
                            column: "n".into(),
                            operator: CompareOperator::LessThan,
                            value: TransformValue::Number(10.0),
                        },
                    },
                    TransformStep::FillDown {
                        columns: vec!["REGION".into(), "team".into()],
                        up,
                    },
                ],
            };
            store.execute_transform("out", &pipeline).unwrap();
            let (_, rows, _) = store
                .rows("SELECT region, team FROM out ORDER BY _rid", &[], 10)
                .unwrap();
            rows.into_iter()
                .map(|row| {
                    row.iter()
                        .map(|value| match value {
                            Scalar::Text(text) => text.clone(),
                            Scalar::Empty => "-".into(),
                            other => format!("{other:?}"),
                        })
                        .collect::<Vec<_>>()
                        .join("/")
                })
                .collect::<Vec<_>>()
        };
        // Down: rows before the first value stay empty (Power Query "Fill down").
        assert_eq!(
            run(false),
            vec!["-/-", "서울/A", "서울/A", "서울/B", "부산/B", "부산/B"]
        );
        assert_eq!(
            run(true),
            vec!["서울/A", "서울/A", "부산/B", "부산/B", "부산/-", "-/-"]
        );
        let saved: TransformStep =
            serde_json::from_str(r#"{"type":"fill_down","columns":["region"]}"#).unwrap();
        assert_eq!(
            saved,
            TransformStep::FillDown {
                columns: vec!["region".into()],
                up: false
            }
        );
        // It looks at neighbouring rows, so it needs a full run.
        let pipeline = TransformPipeline {
            source_table: "report".into(),
            steps: vec![saved],
        };
        assert!(store
            .execute_transform_incremental("report_inc", &pipeline, None, None)
            .is_err());
        let empty = TransformPipeline {
            source_table: "report".into(),
            steps: vec![TransformStep::FillDown {
                columns: vec![],
                up: false,
            }],
        };
        assert!(store.execute_transform("bad", &empty).is_err());
    }

    #[test]
    fn remove_blank_rows_drops_rows_with_only_empty_or_whitespace_values() {
        let mut store = DataStore::open_in_memory().unwrap();
        // Separator lines in an imported report: NULLs, empty and space-only text.
        store.create_table_from_sql(
            "report",
            "SELECT * FROM (VALUES ('서울', 1.0, 'x'), (NULL, NULL, NULL), ('', NULL, '  '), (NULL, 0.0, NULL), ('부산', NULL, NULL), ('  ', NULL, 'memo')) AS t(region, amount, note)",
        ).unwrap();
        let mut run = |columns: Vec<String>| {
            let pipeline = TransformPipeline {
                source_table: "report".into(),
                steps: vec![TransformStep::RemoveBlankRows { columns }],
            };
            store.execute_transform("out", &pipeline).unwrap();
            let (_, rows, _) = store
                .rows("SELECT _rid FROM out ORDER BY _rid", &[], 10)
                .unwrap();
            rows.into_iter()
                .map(|row| match row[0] {
                    Scalar::Number(n) => n as i64,
                    ref other => panic!("{other:?}"),
                })
                .collect::<Vec<_>>()
        };
        // Every column: a zero is a value, so only rows 2 and 3 go.
        assert_eq!(run(vec![]), vec![1, 4, 5, 6]);
        // Chosen columns only (case-insensitive names).
        assert_eq!(run(vec!["REGION".into(), "amount".into()]), vec![1, 4, 5]);
        let saved: TransformStep = serde_json::from_str(r#"{"type":"remove_blank_rows"}"#).unwrap();
        assert_eq!(saved, TransformStep::RemoveBlankRows { columns: vec![] });
        // A row-by-row filter, so incremental runs append only new rows.
        let pipeline = TransformPipeline {
            source_table: "report".into(),
            steps: vec![saved],
        };
        let first = store
            .execute_transform_incremental("report_inc", &pipeline, None, None)
            .unwrap();
        assert_eq!(first.table.rows, 4);
        let missing = TransformPipeline {
            source_table: "report".into(),
            steps: vec![TransformStep::RemoveBlankRows {
                columns: vec!["nope".into()],
            }],
        };
        assert!(store.execute_transform("bad", &missing).is_err());
    }

    #[test]
    fn extract_text_matches_excel_left_right_textbefore_and_textafter() {
        use crate::transform::TextExtract;
        let mut store = DataStore::open_in_memory().unwrap();
        store.create_table_from_sql(
            "mails",
            "SELECT * FROM (VALUES ('kim@corp.co.kr', 1), ('서울시 강남구', 2), ('no-at-sign', 3), ('a--b--c', 4), ('', 5), (NULL, 6)) AS t(email, n)",
        ).unwrap();
        let mut run = |extract: TextExtract, delimiter_filter: bool| {
            let mut steps = Vec::new();
            if delimiter_filter {
                // A filter before the extract binds a parameter of its own; the
                // extract's placeholders must stay in front of it.
                steps.push(TransformStep::Filter {
                    predicate: crate::transform::FilterExpr::TextMatch {
                        column: "email".into(),
                        mode: crate::transform::TextMatchMode::NotContains,
                        text: "zzz".into(),
                        case_sensitive: false,
                    },
                });
            }
            steps.push(TransformStep::ExtractText {
                column: "email".into(),
                extract,
                as_name: Some("part".into()),
            });
            let pipeline = TransformPipeline {
                source_table: "mails".into(),
                steps,
            };
            store.execute_transform("out", &pipeline).unwrap();
            let (columns, rows, _) = store
                .rows("SELECT * FROM out ORDER BY _rid", &[], 10)
                .unwrap();
            assert_eq!(
                columns
                    .iter()
                    .filter(|c| c.as_str() != "_rid")
                    .cloned()
                    .collect::<Vec<_>>(),
                vec!["email", "n", "part"]
            );
            rows.into_iter()
                .map(|row| match row.last().unwrap() {
                    Scalar::Text(text) => text.clone(),
                    Scalar::Empty => "(null)".into(),
                    other => format!("{other:?}"),
                })
                .collect::<Vec<_>>()
        };
        let d = |s: &str| s.to_string();
        assert_eq!(
            run(TextExtract::First { count: 3 }, false),
            vec!["kim", "서울시", "no-", "a--", "", "(null)"]
        );
        assert_eq!(
            run(TextExtract::Last { count: 3 }, true),
            vec![".kr", "강남구", "ign", "--c", "", "(null)"]
        );
        // TEXTAFTER("kim@corp.co.kr", "@") = "corp.co.kr"; no delimiter gives NULL (Excel #N/A).
        assert_eq!(
            run(
                TextExtract::After {
                    delimiter: d("@"),
                    from_end: false
                },
                true
            ),
            vec![
                "corp.co.kr",
                "(null)",
                "(null)",
                "(null)",
                "(null)",
                "(null)"
            ]
        );
        assert_eq!(
            run(
                TextExtract::Before {
                    delimiter: d("@"),
                    from_end: false
                },
                false
            ),
            vec!["kim", "(null)", "(null)", "(null)", "(null)", "(null)"]
        );
        // TEXTBEFORE(..., ".", -1) and TEXTAFTER(..., ".", -1); multi-character delimiters.
        assert_eq!(
            run(
                TextExtract::Before {
                    delimiter: d("."),
                    from_end: true
                },
                true
            ),
            vec![
                "kim@corp.co",
                "(null)",
                "(null)",
                "(null)",
                "(null)",
                "(null)"
            ]
        );
        assert_eq!(
            run(
                TextExtract::After {
                    delimiter: d("."),
                    from_end: true
                },
                false
            ),
            vec!["kr", "(null)", "(null)", "(null)", "(null)", "(null)"]
        );
        assert_eq!(
            run(
                TextExtract::Before {
                    delimiter: d("--"),
                    from_end: true
                },
                false
            )[3],
            "a--b"
        );
        assert_eq!(
            run(
                TextExtract::After {
                    delimiter: d("--"),
                    from_end: false
                },
                true
            )[3],
            "b--c"
        );
        assert_eq!(
            run(
                TextExtract::After {
                    delimiter: d(" "),
                    from_end: false
                },
                false
            )[1],
            "강남구"
        );
        // Without a new name the column is replaced; the step runs row by row.
        let pipeline = TransformPipeline {
            source_table: "mails".into(),
            steps: vec![TransformStep::ExtractText {
                column: "email".into(),
                extract: TextExtract::Before {
                    delimiter: d("@"),
                    from_end: false,
                },
                as_name: None,
            }],
        };
        store.execute_transform("inplace", &pipeline).unwrap();
        let (_, rows, _) = store
            .rows("SELECT email FROM inplace ORDER BY _rid", &[], 1)
            .unwrap();
        assert_eq!(rows[0][0], Scalar::Text("kim".into()));
        assert!(store
            .execute_transform_incremental("inplace_inc", &pipeline, None, None)
            .is_ok());
        let saved: TransformStep = serde_json::from_str(
            r#"{"type":"extract_text","column":"email","extract":{"kind":"after","delimiter":"@"}}"#,
        ).unwrap();
        assert_eq!(
            saved,
            TransformStep::ExtractText {
                column: "email".into(),
                extract: TextExtract::After {
                    delimiter: d("@"),
                    from_end: false
                },
                as_name: None
            }
        );
        let bad = TransformPipeline {
            source_table: "mails".into(),
            steps: vec![TransformStep::ExtractText {
                column: "email".into(),
                extract: TextExtract::First { count: 0 },
                as_name: None,
            }],
        };
        assert!(store.execute_transform("bad", &bad).is_err());
    }

    #[test]
    fn computed_column_does_arithmetic_like_an_excel_formula() {
        use crate::transform::{ArithmeticOperator as Op, Operand};
        let mut store = DataStore::open_in_memory().unwrap();
        store.create_table_from_sql(
            "orders",
            "SELECT * FROM (VALUES (1, 2.5, '4'), (2, 3.0, ' 2 '), (3, NULL, '1'), (4, 7.0, 'N/A'), (5, 1.0, '0'), (6, 1e300, '1e300'), (7, -2.5, '1')) AS t(id, price, qty)",
        ).unwrap();
        let col = |name: &str| Operand::Column { name: name.into() };
        let num = |value: f64| Operand::Number { value };
        let mut run = |left: Operand, operator: Op, right: Operand, round: Option<i32>| {
            let pipeline = TransformPipeline {
                source_table: "orders".into(),
                steps: vec![TransformStep::ComputedColumn {
                    as_name: "amount".into(),
                    left,
                    operator,
                    right,
                    round,
                }],
            };
            store.execute_transform("out", &pipeline).unwrap();
            let (columns, rows, _) = store
                .rows("SELECT * FROM out ORDER BY _rid", &[], 10)
                .unwrap();
            assert_eq!(columns.last().unwrap(), "amount");
            rows.into_iter()
                .map(|row| match row.last().unwrap() {
                    Scalar::Number(n) => format!("{n}"),
                    Scalar::Empty => "(null)".into(),
                    other => format!("{other:?}"),
                })
                .collect::<Vec<_>>()
        };
        // Number text reads as a number; NULL and non-numbers give NULL.
        assert_eq!(
            run(col("price"), Op::Multiply, col("qty"), None)[..5],
            ["10", "6", "(null)", "(null)", "0"]
        );
        // Division by zero is NULL (Excel #DIV/0!).
        assert_eq!(
            run(col("price"), Op::Divide, col("qty"), None)[..5],
            ["0.625", "1.5", "(null)", "(null)", "(null)"]
        );
        assert_eq!(
            run(col("price"), Op::Subtract, num(0.5), None)[..2],
            ["2", "2.5"]
        );
        assert_eq!(
            run(num(100.0), Op::Add, col("id"), None)[..2],
            ["101", "102"]
        );
        // ROUND rounds half away from zero, also with negative digits.
        let rounded = run(col("price"), Op::Divide, num(4.0), Some(1));
        assert_eq!(rounded[0], "0.6"); // 0.625 → 0.6
        assert_eq!(rounded[6], "-0.6"); // -0.625 → -0.6
        assert_eq!(run(col("price"), Op::Add, num(0.0), Some(0))[6], "-3"); // ROUND(-2.5,0) = -3
        assert_eq!(
            run(col("id"), Op::Multiply, num(1234.0), Some(-2))[0],
            "1200"
        );
        // Overflow is NULL (Excel #NUM!), not infinity.
        assert_eq!(
            run(col("price"), Op::Multiply, col("qty"), None)[5],
            "(null)"
        );
        assert!(store
            .execute_transform_incremental(
                "inc",
                &TransformPipeline {
                    source_table: "orders".into(),
                    steps: vec![TransformStep::ComputedColumn {
                        as_name: "amount".into(),
                        left: col("price"),
                        operator: Op::Add,
                        right: col("qty"),
                        round: None
                    }],
                },
                None,
                None
            )
            .is_ok());
        let saved: TransformStep = serde_json::from_str(
            r#"{"type":"computed_column","as_name":"amount","left":{"kind":"column","name":"price"},"operator":"multiply","right":{"kind":"number","value":1.1}}"#,
        ).unwrap();
        assert_eq!(
            saved,
            TransformStep::ComputedColumn {
                as_name: "amount".into(),
                left: col("price"),
                operator: Op::Multiply,
                right: num(1.1),
                round: None
            }
        );
        for bad in [
            TransformStep::ComputedColumn {
                as_name: "price".into(),
                left: col("price"),
                operator: Op::Add,
                right: num(1.0),
                round: None,
            },
            TransformStep::ComputedColumn {
                as_name: "x".into(),
                left: col("nope"),
                operator: Op::Add,
                right: num(1.0),
                round: None,
            },
            TransformStep::ComputedColumn {
                as_name: "x".into(),
                left: col("price"),
                operator: Op::Add,
                right: num(f64::NAN),
                round: None,
            },
            TransformStep::ComputedColumn {
                as_name: "x".into(),
                left: col("price"),
                operator: Op::Add,
                right: num(1.0),
                round: Some(16),
            },
        ] {
            assert!(store
                .execute_transform(
                    "bad",
                    &TransformPipeline {
                        source_table: "orders".into(),
                        steps: vec![bad]
                    }
                )
                .is_err());
        }
    }

    #[test]
    fn conditional_column_takes_the_first_matching_rule_like_excel_ifs() {
        use crate::transform::{CompareOperator, ConditionalRule, FilterExpr, TextMatchMode};
        let mut store = DataStore::open_in_memory().unwrap();
        store.create_table_from_sql(
            "orders",
            "SELECT * FROM (VALUES (5, 'A-1'), (50, 'B-2'), (500, 'A-3'), (NULL, 'C-4'), (100, NULL)) AS t(amount, code)",
        ).unwrap();
        let ge = |n: f64| FilterExpr::Compare {
            column: "amount".into(),
            operator: CompareOperator::GreaterThanOrEqual,
            value: TransformValue::Number(n),
        };
        let mut run = |rules: Vec<ConditionalRule>, default: Option<TransformValue>| {
            let pipeline = TransformPipeline {
                source_table: "orders".into(),
                steps: vec![
                    TransformStep::Filter {
                        predicate: FilterExpr::TextMatch {
                            column: "code".into(),
                            mode: TextMatchMode::NotContains,
                            text: "z".into(),
                            case_sensitive: false,
                        },
                    },
                    TransformStep::ConditionalColumn {
                        as_name: "band".into(),
                        rules,
                        default,
                    },
                ],
            };
            store.execute_transform("out", &pipeline).unwrap();
            let (columns, rows, _) = store
                .rows("SELECT * FROM out ORDER BY _rid", &[], 10)
                .unwrap();
            assert_eq!(columns.last().map(String::as_str), Some("band"));
            rows.into_iter()
                .map(|row| match row.last().unwrap() {
                    Scalar::Text(text) => text.clone(),
                    Scalar::Number(n) => format!("{n}"),
                    Scalar::Bool(b) => format!("{b}"),
                    Scalar::Empty => "(null)".into(),
                    other => format!("{other:?}"),
                })
                .collect::<Vec<_>>()
        };
        // First match wins (500 is also >= 10), NULL compares false, mixed values become text.
        let bands = vec![
            ConditionalRule {
                condition: ge(100.0),
                value: TransformValue::Text("large".into()),
            },
            ConditionalRule {
                condition: ge(10.0),
                value: TransformValue::Number(2.0),
            },
        ];
        assert_eq!(
            run(bands.clone(), Some(TransformValue::Text("small".into()))),
            vec!["small", "2", "large", "small", "large"]
        );
        assert_eq!(
            run(bands, None),
            vec!["(null)", "2", "large", "(null)", "large"]
        );
        // All numbers stay numbers; text conditions work too.
        let prefix = vec![ConditionalRule {
            condition: FilterExpr::TextMatch {
                column: "code".into(),
                mode: TextMatchMode::StartsWith,
                text: "a-".into(),
                case_sensitive: false,
            },
            value: TransformValue::Number(1.0),
        }];
        assert_eq!(
            run(prefix, Some(TransformValue::Number(0.0))),
            vec!["1", "0", "1", "0", "0"]
        );
        let saved: TransformStep = serde_json::from_str(
            r#"{"type":"conditional_column","as_name":"vip","rules":[{"condition":{"op":"is_null","column":"code","negated":false},"value":{"type":"boolean","value":true}}]}"#,
        ).unwrap();
        assert!(
            matches!(saved, TransformStep::ConditionalColumn { ref default, .. } if default.is_none())
        );
    }

    #[test]
    fn text_match_filters_contain_start_and_end_ignoring_case() {
        use crate::transform::{FilterExpr, TextMatchMode};
        let mut store = DataStore::open_in_memory().unwrap();
        store.create_table_from_sql(
            "pay",
            "SELECT * FROM (VALUES ('신한카드 결제'), ('계좌이체'), ('VISA card'), (NULL), ('카드')) AS t(memo)",
        ).unwrap();
        let mut run = |mode, text: &str, case_sensitive| {
            let pipeline = TransformPipeline {
                source_table: "pay".into(),
                steps: vec![TransformStep::Filter {
                    predicate: FilterExpr::TextMatch {
                        column: "MEMO".into(),
                        mode,
                        text: text.into(),
                        case_sensitive,
                    },
                }],
            };
            store.execute_transform("out", &pipeline).unwrap();
            let (_, rows, _) = store
                .rows("SELECT memo FROM out ORDER BY _rid", &[], 10)
                .unwrap();
            rows.into_iter()
                .map(|row| match &row[0] {
                    Scalar::Text(text) => text.clone(),
                    Scalar::Empty => "(null)".into(),
                    other => format!("{other:?}"),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            run(TextMatchMode::Contains, "카드", false),
            vec!["신한카드 결제", "카드"]
        );
        assert_eq!(
            run(TextMatchMode::Contains, "CARD", false),
            vec!["VISA card"]
        );
        assert!(run(TextMatchMode::Contains, "CARD", true).is_empty());
        assert_eq!(
            run(TextMatchMode::NotContains, "카드", false),
            vec!["계좌이체", "VISA card", "(null)"]
        );
        assert_eq!(
            run(TextMatchMode::StartsWith, "visa", false),
            vec!["VISA card"]
        );
        assert_eq!(
            run(TextMatchMode::EndsWith, "결제", false),
            vec!["신한카드 결제"]
        );
        // A wildcard-looking or quote-bearing text is a literal bound parameter.
        assert!(run(TextMatchMode::Contains, "%' OR 1=1 --", false).is_empty());
        let empty = TransformPipeline {
            source_table: "pay".into(),
            steps: vec![TransformStep::Filter {
                predicate: FilterExpr::TextMatch {
                    column: "memo".into(),
                    mode: TextMatchMode::Contains,
                    text: String::new(),
                    case_sensitive: false,
                },
            }],
        };
        assert!(store.execute_transform("out2", &empty).is_err());
    }

    #[test]
    fn profile_reports_null_empty_distinct_and_range_statistics() {
        let mut store = store_with_sales();
        let profile = store.profile("sales").unwrap();
        assert_eq!(profile.row_count, 4);
        let amount = profile.columns.iter().find(|c| c.name == "amount").unwrap();
        assert_eq!(amount.null_count, 1);
        assert_eq!(amount.distinct_count, 3);
        assert_eq!(amount.min, Some(Scalar::Number(100.0)));
        assert_eq!(amount.max, Some(Scalar::Number(300.0)));
        let region = profile.columns.iter().find(|c| c.name == "region").unwrap();
        assert_eq!(region.distinct_count, 3);
        assert_eq!(region.empty_count, 0);
    }

    #[test]
    fn inspect_csv_schema_does_not_import_or_mutate_a_table() {
        let path =
            std::env::temp_dir().join(format!("cellx-inspect-schema-{}.csv", std::process::id()));
        fs::write(&path, "region,amount\nSeoul,12.5\nBusan,7.25\n").unwrap();
        let store = DataStore::open_in_memory().unwrap();
        let schema = store.inspect_file_schema(&path, "ko-KR").unwrap();
        assert_eq!(
            schema
                .iter()
                .map(|column| column.name.as_str())
                .collect::<Vec<_>>(),
            vec!["region", "amount"]
        );
        assert_eq!(schema[0].kind, ColumnKind::Text);
        assert_eq!(schema[1].kind, ColumnKind::Number);
        assert!(!store.has_table("schema_preview"));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn inspect_cp949_csv_schema_decodes_korean_headers() {
        let path =
            std::env::temp_dir().join(format!("cellx-inspect-cp949-{}.csv", std::process::id()));
        let (bytes, _, _) = encoding_rs::EUC_KR.encode("지역,금액\n서울,12\n부산,7\n");
        fs::write(&path, &bytes).unwrap();
        let store = DataStore::open_in_memory().unwrap();
        let schema = store.inspect_file_schema(&path, "ko-KR").unwrap();
        assert_eq!(
            schema.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            vec!["지역", "금액"]
        );
        assert_eq!(schema[1].kind, ColumnKind::Number);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn inspect_utf16_csv_schema_uses_the_import_encoding() {
        let path =
            std::env::temp_dir().join(format!("cellx-inspect-utf16-{}.csv", std::process::id()));
        let mut bytes = vec![0xff, 0xfe];
        for unit in "name,amount\nalpha,12\n".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        fs::write(&path, bytes).unwrap();
        let store = DataStore::open_in_memory().unwrap();
        let schema = store.inspect_file_schema(&path, "ko-KR").unwrap();
        assert_eq!(schema.len(), 2);
        assert_eq!(schema[0].name, "name");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn incremental_transform_appends_only_new_source_rows() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql(
                "sales",
                "SELECT * FROM (VALUES ('a', 10), ('b', 20)) AS t(region, amount)",
            )
            .unwrap();
        let pipeline = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![TransformStep::SelectColumns {
                columns: vec!["region".into(), "amount".into()],
            }],
        };
        let first = store
            .execute_transform_incremental("clean_sales", &pipeline, None, None)
            .unwrap();
        assert_eq!(first.table.rows, 2);
        assert_eq!(first.watermark, 2);
        assert!(first.full);

        store
            .conn
            .execute("INSERT INTO sales VALUES (3, 'c', 30)", [])
            .unwrap();
        let second = store
            .execute_transform_incremental(
                "clean_sales",
                &pipeline,
                Some(first.watermark),
                Some(&first.signature),
            )
            .unwrap();
        assert_eq!(second.table.rows, 3);
        assert_eq!(second.watermark, 3);
        assert!(!second.full);
        let (columns, rows, _) = store
            .rows(
                "SELECT _rid, region, amount FROM clean_sales ORDER BY _rid",
                &[],
                10,
            )
            .unwrap();
        assert_eq!(columns, vec!["_rid", "region", "amount"]);
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn incremental_transform_rebuilds_when_the_source_was_replaced_or_edited() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql(
                "sales",
                "SELECT * FROM (VALUES ('a', 10), ('b', 20)) AS t(region, amount)",
            )
            .unwrap();
        let pipeline = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![TransformStep::SelectColumns {
                columns: vec!["region".into(), "amount".into()],
            }],
        };
        let first = store
            .execute_transform_incremental("out", &pipeline, None, None)
            .unwrap();
        // Re-imported with three different rows: _rid starts at 1 again.
        store
            .create_table_from_sql(
                "sales",
                "SELECT * FROM (VALUES ('x', 1), ('y', 2), ('z', 3)) AS t(region, amount)",
            )
            .unwrap();
        let second = store
            .execute_transform_incremental(
                "out",
                &pipeline,
                Some(first.watermark),
                Some(&first.signature),
            )
            .unwrap();
        assert!(
            second.full,
            "a replaced source must not be appended to the old output"
        );
        assert_eq!(second.table.rows, 3);
        assert_eq!(
            store
                .scalar("SELECT count(*) FROM out WHERE region IN ('a', 'b')", &[])
                .unwrap(),
            Scalar::Number(0.0)
        );

        // An edit to an already processed row also rebuilds.
        store
            .conn
            .execute("UPDATE sales SET amount = 99 WHERE _rid = 1", [])
            .unwrap();
        let third = store
            .execute_transform_incremental(
                "out",
                &pipeline,
                Some(second.watermark),
                Some(&second.signature),
            )
            .unwrap();
        assert!(third.full);
        assert_eq!(
            store
                .scalar("SELECT amount FROM out WHERE _rid = 1", &[])
                .unwrap(),
            Scalar::Number(99.0)
        );

        // Unchanged: appends only.
        let fourth = store
            .execute_transform_incremental(
                "out",
                &pipeline,
                Some(third.watermark),
                Some(&third.signature),
            )
            .unwrap();
        assert!(!fourth.full);
        assert_eq!(fourth.table.rows, 3);
    }

    #[test]
    fn incremental_transform_rejects_aggregates_and_order_sensitive_steps() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql(
                "sales",
                "SELECT * FROM (VALUES ('a', 10)) AS t(region, amount)",
            )
            .unwrap();
        let pipeline = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![TransformStep::GroupBy {
                columns: vec!["region".into()],
                aggregates: vec![],
            }],
        };
        let error = store
            .execute_transform_incremental("summary", &pipeline, None, None)
            .unwrap_err();
        assert!(error.to_string().contains("증분 실행"));

        let union = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![TransformStep::Union {
                table: "archive".into(),
                all: true,
            }],
        };
        store
            .create_table_from_sql("archive", "SELECT * FROM sales")
            .unwrap();
        assert!(store
            .execute_transform_incremental("union_out", &union, None, None)
            .unwrap_err()
            .to_string()
            .contains("증분 실행"));

        let window = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![TransformStep::Window {
                function: crate::transform::WindowFunction::RowNumber,
                column: None,
                partition_by: vec![],
                order_by: vec![crate::transform::SortKey {
                    column: "amount".into(),
                    descending: false,
                }],
                offset: 0,
                as_name: "rn".into(),
            }],
        };
        assert!(store
            .execute_transform_incremental("window_out", &window, None, None)
            .unwrap_err()
            .to_string()
            .contains("증분 실행"));
    }

    #[test]
    fn keyset_page_advances_by_stable_row_id_without_offset() {
        let mut store = store_with_sales();
        let first = store.page_after_rid("sales", None, 2, &[]).unwrap();
        assert_eq!(first.row_ids, vec![1, 2]);
        assert_eq!(first.total, 4);

        let second = store
            .page_after_rid("sales", first.row_ids.last().copied(), 2, &[])
            .unwrap();
        assert_eq!(second.row_ids, vec![3, 4]);
        assert_eq!(second.total, 4);

        let filtered = store
            .page_after_rid(
                "sales",
                None,
                10,
                &[ColumnFilter {
                    column: "region".into(),
                    criterion: "서울".into(),
                }],
            )
            .unwrap();
        assert_eq!(filtered.total, 2);
        assert_eq!(filtered.rows.len(), 2);
    }

    #[test]
    fn page_sorts_and_filters() {
        let mut s = store_with_sales();
        let page = s
            .page(
                "sales",
                0,
                10,
                Some(&Sort {
                    column: "amount".into(),
                    descending: true,
                }),
                &[ColumnFilter {
                    column: "region".into(),
                    criterion: "서울".into(),
                }],
            )
            .unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.rows[0][1], Scalar::Number(300.0));
    }

    #[test]
    fn transform_pipeline_creates_a_separate_result_table() {
        use crate::transform::{
            CompareOperator, FilterExpr, SortKey, TransformPipeline, TransformStep, TransformValue,
        };

        let mut store = store_with_sales();
        let pipeline = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![
                TransformStep::Filter {
                    predicate: FilterExpr::Compare {
                        column: "status".into(),
                        operator: CompareOperator::NotEqual,
                        value: TransformValue::Text("취소".into()),
                    },
                },
                TransformStep::SelectColumns {
                    columns: vec!["region".into(), "amount".into()],
                },
                TransformStep::Sort {
                    keys: vec![SortKey {
                        column: "amount".into(),
                        descending: true,
                    }],
                },
            ],
        };

        let result = store.execute_transform("sales_clean", &pipeline).unwrap();
        assert_eq!(result.rows, 3);
        assert_eq!(
            result
                .columns
                .iter()
                .map(|column| column.name.as_str())
                .collect::<Vec<_>>(),
            vec!["region", "amount"]
        );
        assert_eq!(
            store
                .scalar("SELECT amount FROM sales_clean LIMIT 1", &[])
                .unwrap(),
            Scalar::Number(300.0)
        );
        assert_eq!(store.table_info("sales").unwrap().rows, 4);
    }

    #[test]
    fn union_and_window_pipeline_executes_against_duckdb() {
        use crate::transform::{SortKey, TransformPipeline, TransformStep, WindowFunction};

        let mut store = DataStore::open_in_memory().unwrap();
        store.create_table_from_sql(
            "orders",
            "SELECT * FROM (VALUES ('a', 10.0::DOUBLE, 1), ('a', 20.0, 2), ('b', 7.0, 1)) AS t(region, amount, day)",
        ).unwrap();
        store.create_table_from_sql(
            "archive",
            "SELECT * FROM (VALUES ('a', 5.0::DOUBLE, 0), ('c', 2.0, 1)) AS t(region, amount, day)",
        ).unwrap();

        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![
                TransformStep::Union {
                    table: "archive".into(),
                    all: true,
                },
                TransformStep::Window {
                    function: WindowFunction::RunningSum,
                    column: Some("amount".into()),
                    partition_by: vec!["region".into()],
                    order_by: vec![SortKey {
                        column: "day".into(),
                        descending: false,
                    }],
                    offset: 0,
                    as_name: "running_amount".into(),
                },
                TransformStep::Window {
                    function: WindowFunction::Lag,
                    column: Some("amount".into()),
                    partition_by: vec!["region".into()],
                    order_by: vec![SortKey {
                        column: "day".into(),
                        descending: false,
                    }],
                    offset: 1,
                    as_name: "previous_amount".into(),
                },
            ],
        };
        assert!(
            store.execute_transform("archive", &pipeline).is_err(),
            "union input cannot be overwritten"
        );
        let result = store.execute_transform("combined", &pipeline).unwrap();
        assert_eq!(result.rows, 5);
        let (_, rows, _) = store.rows(
            "SELECT region, amount, running_amount, previous_amount FROM combined ORDER BY region, day",
            &[],
            10,
        ).unwrap();
        let number = |value| Scalar::Number(value);
        assert_eq!(
            rows[0],
            vec![
                Scalar::Text("a".into()),
                number(5.0),
                number(5.0),
                Scalar::Empty
            ]
        );
        assert_eq!(
            rows[1],
            vec![
                Scalar::Text("a".into()),
                number(10.0),
                number(15.0),
                number(5.0)
            ]
        );
        assert_eq!(
            rows[2],
            vec![
                Scalar::Text("a".into()),
                number(20.0),
                number(35.0),
                number(10.0)
            ]
        );
        assert_eq!(
            rows[3],
            vec![
                Scalar::Text("b".into()),
                number(7.0),
                number(7.0),
                Scalar::Empty
            ]
        );
        assert_eq!(
            rows[4],
            vec![
                Scalar::Text("c".into()),
                number(2.0),
                number(2.0),
                Scalar::Empty
            ]
        );
    }

    #[test]
    fn percent_of_total_divides_by_the_grand_or_partition_total() {
        use crate::transform::{
            AggregateFunction, AggregateSpec, TransformPipeline, TransformStep, WindowFunction,
        };

        let mut store = DataStore::open_in_memory().unwrap();
        store.create_table_from_sql(
            "orders",
            "SELECT * FROM (VALUES ('a', 'x', 10), ('a', 'y', 30), ('b', 'x', 60), ('c', 'x', 0), ('c', 'y', NULL)) AS t(region, item, amount)",
        ).unwrap();
        let share = |partition: &[&str], name: &str| TransformStep::Window {
            function: WindowFunction::PercentOfTotal,
            column: Some("total".into()),
            partition_by: partition.iter().map(|s| s.to_string()).collect(),
            order_by: vec![],
            offset: 0,
            as_name: name.into(),
        };
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![
                TransformStep::GroupBy {
                    columns: vec!["region".into(), "item".into()],
                    aggregates: vec![AggregateSpec {
                        function: AggregateFunction::Sum,
                        column: Some("amount".into()),
                        as_name: "total".into(),
                    }],
                },
                share(&[], "of_all"),
                share(&["region"], "of_region"),
            ],
        };
        store.execute_transform("shares", &pipeline).unwrap();
        let (_, rows, _) = store
            .rows(
                "SELECT of_all, of_region FROM shares ORDER BY region, item",
                &[],
                10,
            )
            .unwrap();
        let number = Scalar::Number;
        assert_eq!(rows[0], vec![number(0.1), number(0.25)]);
        assert_eq!(rows[1], vec![number(0.3), number(0.75)]);
        assert_eq!(rows[2], vec![number(0.6), number(1.0)]);
        // A zero total and an empty value give empty shares.
        assert_eq!(rows[3], vec![number(0.0), Scalar::Empty]);
        assert_eq!(rows[4], vec![Scalar::Empty, Scalar::Empty]);
    }

    #[test]
    fn union_numbers_rows_source_first_and_distinct_keeps_the_first_copy() {
        use crate::transform::{TransformPipeline, TransformStep};
        let mut store = DataStore::open_in_memory().unwrap();
        // Enough rows that DuckDB splits the scan across threads.
        store
            .create_table_from_sql(
                "left_t",
                "SELECT 'L' || i AS k, i AS n FROM range(200000) t(i)",
            )
            .unwrap();
        store.create_table_from_sql("right_t", "SELECT * FROM (SELECT 'L0' AS k, 0::BIGINT AS n) UNION ALL SELECT 'R' || i, i FROM range(200000) t(i)").unwrap();
        let all = TransformPipeline {
            source_table: "left_t".into(),
            steps: vec![TransformStep::Union {
                table: "right_t".into(),
                all: true,
            }],
        };
        store.execute_transform("all_out", &all).unwrap();
        let (_, rows, _) = store.rows(
            "SELECT count(*) FROM all_out WHERE _rid <> CASE WHEN k LIKE 'L%' AND _rid <= 200000 THEN n + 1 ELSE _rid END",
            &[], 1,
        ).unwrap();
        assert_eq!(
            rows[0][0],
            Scalar::Number(0.0),
            "source rows keep their order and come first"
        );
        let (_, rows, _) = store
            .rows("SELECT k FROM all_out WHERE _rid = 200002", &[], 1)
            .unwrap();
        assert_eq!(rows[0][0], Scalar::Text("R0".into()));

        let distinct = TransformPipeline {
            source_table: "left_t".into(),
            steps: vec![TransformStep::Union {
                table: "right_t".into(),
                all: false,
            }],
        };
        let info = store.execute_transform("distinct_out", &distinct).unwrap();
        assert_eq!(info.rows, 400000);
        let (_, rows, _) = store
            .rows("SELECT _rid FROM distinct_out WHERE k = 'L0'", &[], 2)
            .unwrap();
        assert_eq!(rows, vec![vec![Scalar::Number(1.0)]]);
        let (_, rows, _) = store
            .rows("SELECT max(_rid) FROM distinct_out", &[], 1)
            .unwrap();
        assert_eq!(rows[0][0], Scalar::Number(400000.0), "row ids have no gaps");
    }

    #[test]
    fn a_value_past_the_type_sample_makes_the_column_text_instead_of_failing() {
        let path = std::env::temp_dir().join(format!("cellx-mixed-{}.csv", std::process::id()));
        let mut csv = String::from("id,amount,code\n");
        for i in 0..(CSV_TYPE_SAMPLE_ROWS + 5000) {
            let amount = if i == CSV_TYPE_SAMPLE_ROWS + 4000 {
                "N/A".to_string()
            } else {
                i.to_string()
            };
            csv.push_str(&format!("{i},{amount},{:05}\n", i % 1000));
        }
        fs::write(&path, csv).unwrap();
        let mut store = DataStore::open_in_memory().unwrap();
        let info = store.import_file(&path, "mixed").unwrap();
        let _ = fs::remove_file(&path);
        assert_eq!(info.rows as usize, CSV_TYPE_SAMPLE_ROWS + 5000);
        let kind = |name: &str| info.columns.iter().find(|c| c.name == name).unwrap().kind;
        assert_eq!(kind("id"), ColumnKind::Number);
        assert_eq!(
            kind("amount"),
            ColumnKind::Text,
            "the late N/A keeps every value as text"
        );
        assert_eq!(kind("code"), ColumnKind::Text, "leading zeros are kept");
        let (_, rows, _) = store
            .rows("SELECT code FROM mixed WHERE id = 7", &[], 1)
            .unwrap();
        assert_eq!(rows[0][0], Scalar::Text("00007".into()));
    }

    #[test]
    fn import_combined_appends_files_by_column_name_with_their_origin() {
        let dir = std::env::temp_dir().join(format!("cellx-combine-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let a = dir.join("jan.csv");
        let b = dir.join("feb.csv");
        fs::write(&a, "region,amount\nSeoul,10\nBusan,20\n").unwrap();
        // Columns in another order, one extra, and a text value where jan had numbers.
        fs::write(&b, "amount,region,note\nn/a,Daegu,late\n").unwrap();
        let source = |p: &Path| CombineSource {
            path: p.display().to_string(),
            encoding: None,
            sheet: None,
            header: true,
        };
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql("sales", "SELECT 1 AS keep")
            .unwrap();
        let info = store
            .import_combined(&[source(&a), source(&b)], "sales", "ko-KR")
            .unwrap();
        assert_eq!(info.rows, 3);
        let names: Vec<_> = info.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["source_file", "region", "amount", "note"]);
        let (_, rows, _) = store
            .rows(
                "SELECT _rid, source_file, region, amount, note FROM sales ORDER BY _rid",
                &[],
                10,
            )
            .unwrap();
        let t = |v: &str| Scalar::Text(v.into());
        assert_eq!(
            rows[0],
            vec![
                Scalar::Number(1.0),
                t("jan.csv"),
                t("Seoul"),
                t("10"),
                Scalar::Empty
            ]
        );
        assert_eq!(
            rows[2],
            vec![
                Scalar::Number(3.0),
                t("feb.csv"),
                t("Daegu"),
                t("n/a"),
                t("late")
            ]
        );
        assert!(
            store
                .table_names()
                .unwrap()
                .iter()
                .all(|n| !n.starts_with("_cellx")),
            "parts are dropped"
        );

        // A file that fails leaves the existing sheet as it was.
        let missing = dir.join("missing.csv");
        assert!(store
            .import_combined(&[source(&a), source(&missing)], "sales", "ko-KR")
            .is_err());
        assert_eq!(store.table_info("sales").unwrap().rows, 3);
        assert!(store
            .table_names()
            .unwrap()
            .iter()
            .all(|n| !n.starts_with("_cellx")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn csv_export_writes_iso_dates_and_keeps_fractions_of_a_second() {
        let mut s = DataStore::open_in_memory().unwrap();
        s.create_table_from_sql(
            "t",
            "SELECT DATE '2026-01-31' AS d, TIMESTAMP '2026-01-31 10:20:30' AS whole, TIMESTAMP '2026-01-31 10:20:30.25' AS part",
        )
        .unwrap();
        let path =
            std::env::temp_dir().join(format!("cellx-export-dates-{}.csv", std::process::id()));
        s.export("t", &path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let _ = fs::remove_file(&path);
        assert_eq!(
            text.trim_start_matches('\u{feff}')
                .lines()
                .collect::<Vec<_>>(),
            vec![
                "d,whole,part",
                "2026-01-31,2026-01-31 10:20:30,2026-01-31 10:20:30.25"
            ]
        );
    }

    #[test]
    fn transform_pipeline_cannot_overwrite_its_source() {
        use crate::transform::TransformPipeline;

        let mut store = store_with_sales();
        let pipeline = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![],
        };
        assert!(store.execute_transform("SALES", &pipeline).is_err());
        assert_eq!(store.table_info("sales").unwrap().rows, 4);
    }

    #[test]
    fn join_and_group_by_materialize_expected_aggregates() {
        use crate::transform::{
            AggregateFunction, AggregateSpec, JoinKind, TransformPipeline, TransformStep,
        };

        let mut store = DataStore::open_in_memory().unwrap();
        store.create_table_from_sql(
            "orders",
            "SELECT * FROM (VALUES (1, 10.0::DOUBLE), (1, 20.0), (2, 15.0), (3, 7.0)) AS t(customer_id, amount)",
        ).unwrap();
        store
            .create_table_from_sql(
                "customers",
                "SELECT * FROM (VALUES (1, '서울'), (2, '부산')) AS t(id, region)",
            )
            .unwrap();
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![
                TransformStep::Join {
                    table: "customers".into(),
                    left_column: "customer_id".into(),
                    right_column: "id".into(),
                    kind: JoinKind::Left,
                    suffix: "customer".into(),
                },
                TransformStep::GroupBy {
                    columns: vec!["region".into()],
                    aggregates: vec![AggregateSpec {
                        function: AggregateFunction::Sum,
                        column: Some("amount".into()),
                        as_name: "total".into(),
                    }],
                },
            ],
        };
        assert!(store.execute_transform("customers", &pipeline).is_err());
        assert_eq!(store.table_info("customers").unwrap().rows, 2);
        let result = store
            .execute_transform("regional_totals", &pipeline)
            .unwrap();
        assert_eq!(result.rows, 3);
        assert_eq!(
            store
                .scalar(
                    "SELECT total FROM regional_totals WHERE region = '서울'",
                    &[]
                )
                .unwrap(),
            Scalar::Number(30.0)
        );
        assert_eq!(store.table_info("orders").unwrap().rows, 4);
    }

    #[test]
    fn group_by_counts_distinct_values_and_takes_medians() {
        use crate::transform::{
            AggregateFunction, AggregateSpec, TransformPipeline, TransformStep,
        };

        let mut store = DataStore::open_in_memory().unwrap();
        store.create_table_from_sql(
            "orders",
            "SELECT * FROM (VALUES ('서울', 'a', 10), ('서울', 'a', 40), ('서울', 'b', 20), ('서울', NULL, NULL), \
             ('부산', 'c', 5), ('부산', 'c', 9), ('부산', 'c', 7), ('부산', 'c', 8)) AS t(region, customer, amount)",
        ).unwrap();
        let spec = |function, column: &str, as_name: &str| AggregateSpec {
            function,
            column: Some(column.into()),
            as_name: as_name.into(),
        };
        let pipeline = TransformPipeline {
            source_table: "orders".into(),
            steps: vec![TransformStep::GroupBy {
                columns: vec!["region".into()],
                aggregates: vec![
                    spec(AggregateFunction::CountDistinct, "customer", "customers"),
                    spec(AggregateFunction::Median, "amount", "median"),
                    spec(AggregateFunction::Median, "customer", "middle_customer"),
                ],
            }],
        };
        store.execute_transform("by_region", &pipeline).unwrap();
        let value = |column: &str, region: &str| {
            store
                .scalar(
                    &format!("SELECT {column} FROM by_region WHERE region = '{region}'"),
                    &[],
                )
                .unwrap()
        };
        // NULL is neither a distinct value nor part of the median (Excel MEDIAN skips blanks).
        assert_eq!(value("customers", "서울"), Scalar::Number(2.0));
        assert_eq!(value("customers", "부산"), Scalar::Number(1.0));
        // Odd count: the middle value, 10 20 40 → 20; even count: the mean of the middle two, 5 7 8 9 → 7.5.
        assert_eq!(value("median", "서울"), Scalar::Number(20.0));
        assert_eq!(value("median", "부산"), Scalar::Number(7.5));
        // Text has no mean: the middle value in sort order (a a b → a). Excel MEDIAN would skip text.
        assert_eq!(value("middle_customer", "서울"), Scalar::Text("a".into()));
    }

    #[test]
    fn pivot_column_spreads_values_into_columns_like_an_excel_pivot() {
        use crate::transform::{
            AggregateFunction, CompareOperator, FilterExpr, TransformPipeline, TransformStep,
            TransformValue,
        };

        let mut store = DataStore::open_in_memory().unwrap();
        store.create_table_from_sql(
            "sales",
            "SELECT * FROM (VALUES ('부산', 1, 10.0, 'x'), ('서울', 1, 5.0, 'x'), ('서울', 2, 7.0, 'y'), ('서울', 1, 3.0, 'y'), \
             ('부산', 3, 99.0, 'x'), ('대구', 4, 1.0, 'skip'), ('부산', 2, NULL, 'x')) AS t(region, month, amount, tag)",
        ).unwrap();
        let pivot =
            |values: &[&str], value_column: Option<&str>, function| TransformStep::PivotColumn {
                column: "month".into(),
                values: values.iter().map(|v| v.to_string()).collect(),
                value_column: value_column.map(Into::into),
                function,
            };
        let skip_tag = TransformStep::Filter {
            predicate: FilterExpr::Compare {
                column: "tag".into(),
                operator: CompareOperator::NotEqual,
                value: TransformValue::Text("skip".into()),
            },
        };
        let select = TransformStep::SelectColumns {
            columns: vec!["region".into(), "month".into(), "amount".into()],
        };
        let pipeline = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![
                skip_tag.clone(),
                select.clone(),
                pivot(&["1", "2"], Some("amount"), AggregateFunction::Sum),
            ],
        };
        store.execute_transform("by_month", &pipeline).unwrap();
        let (columns, rows, _) = store
            .rows("SELECT * FROM by_month ORDER BY _rid", &[], 10)
            .unwrap();
        assert_eq!(columns, ["_rid", "region", "1", "2"]);
        let text = |rows: &[Vec<Scalar>]| {
            rows.iter()
                .map(|row| {
                    row[1..]
                        .iter()
                        .map(|v| match v {
                            Scalar::Number(n) => format!("{n}"),
                            Scalar::Text(t) => t.clone(),
                            Scalar::Empty => "".into(),
                            other => format!("{other:?}"),
                        })
                        .collect::<Vec<_>>()
                        .join("|")
                })
                .collect::<Vec<_>>()
        };
        // Groups keep the order of their first row; a month with no rows (or only NULL amounts) is empty,
        // as in an Excel pivot. Month 3 is not listed, so it is left out; 대구 is filtered before the pivot.
        assert_eq!(text(&rows), ["부산|10|", "서울|8|7"]);

        // Without a value column the cells count rows (0 where none), and later steps see the new columns.
        let counted = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![
                TransformStep::SelectColumns {
                    columns: vec!["region".into(), "month".into()],
                },
                pivot(&["1", "2", "3"], None, AggregateFunction::Count),
                TransformStep::Filter {
                    predicate: FilterExpr::Compare {
                        column: "1".into(),
                        operator: CompareOperator::GreaterThan,
                        value: TransformValue::Number(0.0),
                    },
                },
            ],
        };
        store.execute_transform("counts", &counted).unwrap();
        let (_, rows, _) = store
            .rows("SELECT * FROM counts ORDER BY _rid", &[], 10)
            .unwrap();
        assert_eq!(text(&rows), ["부산|1|1|1", "서울|2|1|0"]);
        assert!(store
            .execute_transform_incremental("inc", &pipeline, None, None)
            .is_err());

        let saved: TransformStep = serde_json::from_str(
            r#"{"type":"pivot_column","column":"month","values":["1"],"value_column":null,"function":"count"}"#,
        ).unwrap();
        assert_eq!(saved, pivot(&["1"], None, AggregateFunction::Count));
        for bad in [
            pivot(&[], Some("amount"), AggregateFunction::Sum),
            pivot(&["1", "1"], Some("amount"), AggregateFunction::Sum),
            pivot(&["region"], None, AggregateFunction::Count),
            pivot(&["1"], None, AggregateFunction::Sum),
            pivot(&["1"], Some("month"), AggregateFunction::Sum),
            pivot(&["_rid"], None, AggregateFunction::Count),
            pivot(&["1"], Some("nope"), AggregateFunction::Sum),
        ] {
            assert!(store
                .execute_transform(
                    "bad",
                    &TransformPipeline {
                        source_table: "sales".into(),
                        steps: vec![select.clone(), bad]
                    }
                )
                .is_err());
        }
    }

    #[test]
    fn transform_preview_is_bounded_and_does_not_create_a_table() {
        use crate::transform::{TransformPipeline, TransformStep};

        let mut store = store_with_sales();
        let pipeline = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![TransformStep::Limit { rows: 1000 }],
        };
        let (columns, rows, truncated) = store.preview_transform(&pipeline, 2).unwrap();
        assert_eq!(columns.len(), 4);
        assert_eq!(rows.len(), 2);
        assert!(truncated);
        assert!(!store.has_table("preview"));
        assert_eq!(store.table_info("sales").unwrap().rows, 4);
    }

    #[test]
    fn user_sql_must_be_a_plain_select() {
        let s = store_with_sales();
        assert!(s
            .validate_user_select("SELECT region, sum(amount) FROM sales GROUP BY 1")
            .is_ok());
        assert!(s.validate_user_select("DROP TABLE sales").is_err());
        assert!(s
            .validate_user_select("SELECT 1; DROP TABLE sales")
            .is_err());
        assert!(s.validate_user_select("SELECT 1; SELECT 2").is_err());
        assert!(s
            .validate_user_select("SELECT * FROM read_csv('/etc/passwd')")
            .is_err());
        assert!(s.validate_user_select("COPY sales TO 'x.csv'").is_err());
        assert!(s.validate_user_select("  ;  ").is_err());
    }

    #[test]
    fn user_sql_reads_only_data_sheets() {
        let s = store_with_sales();
        let unsafe_sql = [
            // Replacement scans: a quoted file name reads the file.
            "SELECT * FROM '/etc/passwd'",
            "SELECT * FROM 'a.csv'",
            "SELECT * FROM \"a.parquet\"",
            "SELECT * FROM 'https://example.com/x.parquet'",
            "SELECT * FROM sales WHERE region IN (SELECT region FROM 'x.parquet')",
            // Other catalogs and schemas, missing and internal tables.
            "SELECT * FROM db.main.t",
            "SELECT * FROM information_schema.tables",
            "SELECT * FROM nowhere",
            "SELECT * FROM _cellx_append_staging",
            // A CTE is visible only in its own query.
            "SELECT * FROM (WITH x AS (SELECT 1) SELECT * FROM x), x",
            // Parameters and functions reaching the environment or settings.
            "SELECT ?",
            "SELECT $1",
            "SELECT getenv('HOME')",
            "SELECT current_setting('threads')",
            "SELECT * FROM sales WHERE region = getenv('USER')",
            "SELECT * FROM query('SELECT 1')",
            "SELECT * FROM glob('*')",
            "DESCRIBE sales",
            "SUMMARIZE sales",
            "SHOW TABLES",
            // DuckDB 2.0 cannot serialize the PIVOT statement form.
            "PIVOT sales ON region USING sum(amount)",
        ];
        for sql in unsafe_sql {
            assert!(
                matches!(s.validate_user_select(sql), Err(CellxError::UnsafeSql(_))),
                "{sql}"
            );
        }
        let path = s
            .validate_user_select("SELECT * FROM 'a.csv'")
            .unwrap_err()
            .to_string();
        assert!(path.contains("가져오기"), "{path}");

        // A `;` inside a string, CTEs, set operations and other SELECT forms pass.
        let a = s
            .analyze_user_select("SELECT * FROM sales WHERE status = 'a;b';")
            .unwrap();
        assert_eq!(a.tables, vec!["sales".to_string()]);
        let a = s
            .analyze_user_select("WITH big AS (SELECT * FROM SALES WHERE amount > 100), r AS (SELECT region FROM big) SELECT * FROM r JOIN main.sales USING (region)")
            .unwrap();
        assert_eq!(a.tables, vec!["sales".to_string()]);
        assert_eq!(a.ctes, vec!["big".to_string(), "r".to_string()]);
        for sql in [
            "VALUES (1), (2)",
            "FROM sales",
            "SELECT region FROM sales UNION ALL SELECT region FROM sales",
            "SELECT * FROM sales QUALIFY row_number() OVER (PARTITION BY region ORDER BY amount) = 1",
            "WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < 3) SELECT * FROM r",
            "SELECT * FROM sales PIVOT (sum(amount) FOR region IN ('서울', '부산'))",
            "SELECT 1 -- 끝 주석",
        ] {
            assert!(s.validate_user_select(sql).is_ok(), "{sql}: {:?}", s.validate_user_select(sql));
        }
    }

    /// Fails when DuckDB gains a function whose name suggests it reads files,
    /// the environment or settings, so the guard's list is looked at again.
    #[test]
    fn forbidden_function_watch() {
        let s = DataStore::open_in_memory().unwrap();
        let mut stmt = s
            .conn
            .prepare(
                "SELECT DISTINCT function_name FROM duckdb_functions()
                 WHERE function_type IN ('scalar', 'macro')
                   AND regexp_matches(function_name, 'read|file|env|setting|glob|query')
                 ORDER BY 1",
            )
            .unwrap();
        let found: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|n| n.unwrap())
            .collect();
        // Reviewed names that are harmless (they touch no file, environment or setting).
        // `current_query*` return the running statement's text or id,
        // `parse_filename` only cuts a path string.
        const REVIEWED_SAFE: &[&str] = &["current_query", "current_query_id", "parse_filename"];
        let unreviewed: Vec<&String> = found
            .iter()
            .filter(|n| {
                !crate::sql_guard::is_forbidden_function(n) && !REVIEWED_SAFE.contains(&n.as_str())
            })
            .collect();
        assert!(
            unreviewed.is_empty(),
            "review these functions for sql_guard: {unreviewed:?}"
        );
    }

    #[test]
    fn sql_function_names_for_completion() {
        let s = DataStore::open_in_memory().unwrap();
        let names = s.sql_function_names().unwrap();
        for wanted in ["sum", "strftime", "upper", "round"] {
            assert!(names.iter().any(|n| n == wanted), "missing {wanted}");
        }
        assert!(names
            .iter()
            .all(|n| !crate::sql_guard::is_forbidden_function(n)));
        assert!(!names
            .iter()
            .any(|n| n.starts_with("__") || n == "getenv" || n.starts_with("read_")));
        assert!(names.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn previewing_a_user_select() {
        let mut s = store_with_sales();
        let p = s
            .preview_user_select(
                "SELECT region, amount FROM sales ORDER BY amount DESC NULLS LAST -- 주석",
                2,
            )
            .unwrap();
        assert_eq!(
            p.columns
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            ["region", "amount"]
        );
        assert_eq!(p.columns[1].kind, ColumnKind::Number);
        assert_eq!(p.rows.len(), 2);
        assert!(p.truncated);
        assert_eq!(p.rows[0][1], Scalar::Number(300.0));
        let all = s.preview_user_select("SELECT * FROM sales", 10).unwrap();
        assert_eq!(all.rows.len(), 4);
        assert!(!all.truncated);
        assert!(s.preview_user_select("SELECT * FROM 'a.csv'", 10).is_err());
        // The preview made no sheet and left the store usable.
        assert_eq!(s.table_names().unwrap(), vec!["sales".to_string()]);
        assert_eq!(s.table_info("sales").unwrap().rows, 4);
    }

    /// The preview's second line of defence: DuckDB refuses writes inside a
    /// `READ ONLY` transaction.
    #[test]
    fn read_only_transactions_refuse_writes() {
        let s = store_with_sales();
        s.conn.execute_batch("BEGIN TRANSACTION READ ONLY").unwrap();
        assert!(s.conn.execute_batch("SELECT count(*) FROM sales").is_ok());
        assert!(s
            .conn
            .execute_batch("INSERT INTO sales (region) VALUES ('x')")
            .is_err());
        s.conn.execute_batch("ROLLBACK").unwrap();
        let n: i64 = s
            .conn
            .query_row("SELECT count(*) FROM sales", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 4);
    }

    #[test]
    fn update_cell_by_row_id() {
        let mut s = store_with_sales();
        let before = s.version("sales");
        s.update_cell("sales", 1, "amount", "111").unwrap();
        assert!(s.version("sales") > before);
        let v = s
            .scalar("SELECT amount FROM sales WHERE _rid = 1", &[])
            .unwrap();
        assert_eq!(v, Scalar::Number(111.0));
    }

    #[test]
    fn recreated_table_never_reuses_a_cache_generation() {
        let mut s = store_with_sales();
        let before = s.version("sales");
        s.drop_table("SALES").unwrap();
        s.create_table_from_sql("sales", "SELECT 1 AS amount")
            .unwrap();
        let after = s.version("sales");
        assert!(after > before, "drop/recreate must advance the generation");
    }
    #[test]
    fn page_limit_is_bounded() {
        let mut s = store_with_sales();
        let page = s.page("sales", 0, u64::MAX, None, &[]).unwrap();
        assert_eq!(page.rows.len(), 4);
        let empty = s.page("sales", 0, 0, None, &[]).unwrap();
        assert!(empty.rows.is_empty());
    }

    #[test]
    fn csv_dates_import_and_export_the_same_way_in_every_language() {
        let path = std::env::temp_dir().join(format!("cellx-iso-dates-{}.csv", std::process::id()));
        fs::write(&path, "id,d\n1,2025-05-04\n2,2025-12-31\n").unwrap();
        for locale in ["ko-KR", "en-US", "ja-JP", "zh-CN", "zh-TW"] {
            let mut s = DataStore::open_in_memory().unwrap();
            let info = s.import_file_with_locale(&path, "t", locale).unwrap();
            assert_eq!(info.columns[1].kind, ColumnKind::Date, "{locale}");
            let out = std::env::temp_dir()
                .join(format!("cellx-iso-out-{}-{locale}.csv", std::process::id()));
            s.export_with_locale("t", &out, locale).unwrap();
            let text = fs::read_to_string(&out).unwrap();
            assert!(text.contains("2025-05-04"), "{locale}: {text}");
            let _ = fs::remove_file(out);
        }
        let _ = fs::remove_file(path);
    }

    #[test]
    fn csv_export_writes_utf8_bom_and_can_be_reimported() {
        let source = store_with_sales();
        let path =
            std::env::temp_dir().join(format!("cellx-locale-export-{}.csv", std::process::id()));
        let _ = fs::remove_file(&path);
        source.export_with_locale("sales", &path, "en-US").unwrap();
        let bytes = fs::read(&path).unwrap();
        assert!(bytes.starts_with(&[0xef, 0xbb, 0xbf]));

        let mut target = DataStore::open_in_memory().unwrap();
        let info = target
            .import_file_with_locale(&path, "roundtrip", "en-US")
            .unwrap();
        assert_eq!(info.rows, 4);
        let count = target
            .scalar("SELECT count(*) FROM roundtrip", &[])
            .unwrap();
        assert_eq!(count, Scalar::Number(4.0));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn csv_import_supports_utf16_bom() {
        let path = std::env::temp_dir().join(format!("cellx-utf16-{}.csv", std::process::id()));
        let mut bytes = vec![0xff, 0xfe];
        for unit in "name,amount\nalpha,12\n".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        fs::write(&path, bytes).unwrap();
        let mut store = DataStore::open_in_memory().unwrap();
        let info = store
            .import_file_with_locale(&path, "utf16_data", "ko-KR")
            .unwrap();
        assert_eq!(info.rows, 1);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn csv_import_rejects_utf32_with_a_specific_error_code() {
        let path = std::env::temp_dir().join(format!("cellx-utf32-{}.csv", std::process::id()));
        fs::write(&path, [0xff, 0xfe, 0x00, 0x00, 0x61, 0x00, 0x00, 0x00]).unwrap();
        let mut store = DataStore::open_in_memory().unwrap();
        let error = store
            .import_file_with_locale(&path, "invalid_csv", "ko-KR")
            .unwrap_err();
        assert_eq!(error.code(), "CSV_ENCODING");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn tsv_import_uses_tab_delimiter_and_utf8_bom() {
        let path = std::env::temp_dir().join(format!("cellx-tsv-{}.tsv", std::process::id()));
        fs::write(
            &path,
            b"\xef\xbb\xbfregion\tamount\nSeoul\t12.5\nBusan\t7.25\n",
        )
        .unwrap();
        let mut store = DataStore::open_in_memory().unwrap();
        let info = store
            .import_file_with_locale(&path, "tsv_data", "ko-KR")
            .unwrap();
        assert_eq!(info.rows, 2);
        assert_eq!(info.columns.len(), 2);
        let _ = fs::remove_file(path);
    }

    fn cp949(text: &str) -> Vec<u8> {
        encoding_rs::EUC_KR.encode(text).0.into_owned()
    }

    #[test]
    fn csv_import_reads_korean_excel_cp949_files() {
        let path = std::env::temp_dir().join(format!("cellx-cp949-{}.csv", std::process::id()));
        // 똠 and 펲 are in CP949 but not in plain EUC-KR.
        fs::write(
            &path,
            cp949("지역,금액,메모\n서울,12,똠방각하\n부산,7,펲\n"),
        )
        .unwrap();
        let mut store = DataStore::open_in_memory().unwrap();
        let info = store
            .import_file_with_locale(&path, "cp949_data", "ko-KR")
            .unwrap();
        assert_eq!(info.rows, 2);
        assert_eq!(
            info.columns
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            ["지역", "금액", "메모"]
        );
        let v = store
            .scalar("SELECT 메모 FROM cp949_data WHERE _rid = 1", &[])
            .unwrap();
        assert_eq!(v, Scalar::Text("똠방각하".into()));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn csv_import_falls_back_when_korean_text_starts_late() {
        // The first 64 KB are ASCII (valid UTF-8); the Korean text comes after.
        let path =
            std::env::temp_dir().join(format!("cellx-cp949-late-{}.csv", std::process::id()));
        let mut text = String::from("id,name\n");
        for i in 0..10_000 {
            text.push_str(&format!("{i},abc\n"));
        }
        text.push_str("10000,한글\n");
        fs::write(&path, cp949(&text)).unwrap();
        let mut store = DataStore::open_in_memory().unwrap();
        let info = store
            .import_file_with_locale(&path, "late", "ko-KR")
            .unwrap();
        assert_eq!(info.rows, 10_001);
        let v = store
            .scalar("SELECT name FROM late WHERE id = 10000", &[])
            .unwrap();
        assert_eq!(v, Scalar::Text("한글".into()));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn csv_import_uses_the_encoding_of_the_ui_language() {
        let path = std::env::temp_dir().join(format!("cellx-sjis-{}.csv", std::process::id()));
        fs::write(
            &path,
            encoding_rs::SHIFT_JIS.encode("地域,金額\n東京,12\n").0,
        )
        .unwrap();
        let mut store = DataStore::open_in_memory().unwrap();
        let info = store
            .import_file_with_locale(&path, "sjis", "ja-JP")
            .unwrap();
        assert_eq!(info.columns[0].name, "地域");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn csv_export_replaces_an_existing_destination_after_success() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql("exported", "SELECT 7 AS value")
            .unwrap();
        let path =
            std::env::temp_dir().join(format!("cellx-atomic-export-{}.csv", std::process::id()));
        fs::write(&path, "old contents").unwrap();

        store.export("exported", &path).unwrap();

        let text = String::from_utf8(fs::read(&path).unwrap()).unwrap();
        assert!(text.contains("value"));
        assert!(text.contains("7"));
        assert!(!text.contains("old contents"));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn csv_export_quotes_header_names_and_handles_empty_tables() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql("odd", "SELECT 1 AS \"a,b\", 'x' AS \"it's\" WHERE false")
            .unwrap();
        let path = std::env::temp_dir().join(format!("cellx-odd-{}.csv", std::process::id()));
        store.export("odd", &path).unwrap();
        let text = String::from_utf8(fs::read(&path).unwrap()).unwrap();
        assert_eq!(text, "\u{feff}\"a,b\",it's\n");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn encoding_is_detected_whatever_the_ui_language() {
        let korean = cp949("지역,금액\n서울특별시,12\n부산광역시,7\n");
        let japanese = encoding_rs::SHIFT_JIS
            .encode("地域,金額\nとうきょう,12\nおおさか,7\n")
            .0
            .into_owned();
        assert_eq!(detect_encoding(&korean, "en-US").unwrap().name(), "cp949");
        assert_eq!(detect_encoding(&korean, "ja-JP").unwrap().name(), "cp949");
        assert_eq!(
            detect_encoding(&japanese, "ko-KR").unwrap().name(),
            "shift_jis"
        );
        let chinese = encoding_rs::GBK
            .encode("地区,金额,备注\n北京市,12,这是我们的数据\n上海市,7,销售额统计\n")
            .0
            .into_owned();
        assert_eq!(detect_encoding(&chinese, "ko-KR").unwrap().name(), "gbk");
        assert_eq!(detect_encoding(&chinese, "zh-CN").unwrap().name(), "gbk");
        let latin = encoding_rs::WINDOWS_1252
            .encode("name,city\nJosé,São Paulo\nRenée,Zürich\n")
            .0
            .into_owned();
        assert_eq!(
            detect_encoding(&latin, "ko-KR").unwrap().name(),
            "windows-1252"
        );
        assert_eq!(
            detect_encoding("a,b\n1,2\n".as_bytes(), "ko-KR")
                .unwrap()
                .name(),
            "utf-8"
        );
        assert_eq!(
            detect_encoding(&[0xff, 0xfe, b'a', 0], "ko-KR")
                .unwrap()
                .name(),
            "utf-16"
        );
    }

    #[test]
    fn import_preview_and_explicit_encoding() {
        let path = std::env::temp_dir().join(format!("cellx-explicit-{}.csv", std::process::id()));
        fs::write(&path, cp949("지역,금액\n서울,12\n")).unwrap();
        let p = DataStore::preview_file(&path, "en-US", None, 10).unwrap();
        assert_eq!(p.encoding, "cp949");
        assert_eq!(p.lines, ["지역,금액", "서울,12"]);
        // Read as UTF-8 on purpose: an encoding error, not garbage.
        let mut store = DataStore::open_in_memory().unwrap();
        let e = store
            .import_file_with_encoding(&path, "x", "ko-KR", Some("utf-8"))
            .unwrap_err();
        assert_eq!(e.code(), "CSV_ENCODING");
        let info = store
            .import_file_with_encoding(&path, "x", "en-US", Some("cp949"))
            .unwrap();
        assert_eq!(info.columns[0].name, "지역");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn export_in_cp949_round_trips_and_refuses_unmappable_text() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql("k", "SELECT '서울' AS 지역, 12 AS 금액")
            .unwrap();
        let path = std::env::temp_dir().join(format!("cellx-cp949-out-{}.csv", std::process::id()));
        store
            .export_with_encoding("k", &path, Some("cp949"))
            .unwrap();
        let bytes = fs::read(&path).unwrap();
        assert!(!bytes.starts_with(&[0xef, 0xbb, 0xbf]));
        assert_eq!(encoding_rs::EUC_KR.decode(&bytes).0, "지역,금액\n서울,12\n");
        let info = store
            .import_file_with_locale(&path, "back", "ko-KR")
            .unwrap();
        assert_eq!(info.columns[0].name, "지역");

        // A failed export must not replace or delete a previously valid destination.
        let previous = fs::read(&path).unwrap();
        store
            .create_table_from_sql("emoji", "SELECT '😀' AS a")
            .unwrap();
        let e = store
            .export_with_encoding("emoji", &path, Some("cp949"))
            .unwrap_err();
        assert_eq!(e.code(), "TEXT_ENCODING");
        assert_eq!(
            fs::read(&path).unwrap(),
            previous,
            "a failed export preserves the previous destination"
        );
    }

    #[test]
    #[ignore]
    fn measure_big_csv() {
        let Ok(src) = std::env::var("CELLX_BIG_CSV") else {
            return;
        };
        let src = Path::new(&src);
        let t = std::time::Instant::now();
        let mut s = DataStore::open_in_memory().unwrap();
        s.import_file_with_locale(src, "o", "ko-KR").unwrap();
        eprintln!("MEASURE utf8 import {:?}", t.elapsed());
        let out = src.with_file_name("o_out.csv");
        let t = std::time::Instant::now();
        s.export("o", &out).unwrap();
        eprintln!("MEASURE export (one pass) {:?}", t.elapsed());
        let tmp = src.with_file_name("o_tmp.csv");
        let t = std::time::Instant::now();
        s.conn.execute_batch(&format!("COPY (SELECT * EXCLUDE (_rid) FROM o ORDER BY _rid) TO '{}' (FORMAT csv, HEADER true)", tmp.display())).unwrap();
        let mut d = File::create(&out).unwrap();
        d.write_all(&[0xef, 0xbb, 0xbf]).unwrap();
        std::io::copy(&mut File::open(&tmp).unwrap(), &mut d).unwrap();
        d.sync_all().unwrap();
        eprintln!("MEASURE export (temp + copy, before) {:?}", t.elapsed());
        let _ = fs::remove_file(&tmp);
        let _ = fs::remove_file(&out);
        let cp = src.with_file_name("o_cp949.csv");
        let text = fs::read_to_string(src).unwrap();
        fs::write(&cp, encoding_rs::EUC_KR.encode(&text).0).unwrap();
        drop(text);
        let t = std::time::Instant::now();
        let mut s2 = DataStore::open_in_memory().unwrap();
        s2.import_file_with_locale(&cp, "o", "ko-KR").unwrap();
        eprintln!("MEASURE cp949 import {:?}", t.elapsed());
        let _ = fs::remove_file(&cp);
    }

    fn sql_step(sql: &str) -> TransformStep {
        TransformStep::Sql {
            sql: sql.into(),
            tables: Vec::new(),
        }
    }

    #[test]
    fn sql_step_reads_the_previous_steps_as_input() {
        use crate::transform::{CompareOperator, FilterExpr};
        let mut store = DataStore::open_in_memory().unwrap();
        store.create_table_from_sql(
            "sales",
            "SELECT * FROM (VALUES ('Seoul', 10), ('Busan', 3), ('Seoul', 7), ('Daegu', 20), ('Busan', 9)) AS t(region, amount)",
        ).unwrap();
        // A data sheet named `input` is hidden by the CTE inside the step.
        store
            .create_table_from_sql("input", "SELECT 'wrong' AS region, 0 AS amt")
            .unwrap();
        let pipeline = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![
                TransformStep::Filter { predicate: FilterExpr::Compare { column: "amount".into(), operator: CompareOperator::GreaterThan, value: TransformValue::Number(5.0) } },
                TransformStep::RenameColumn { from: "amount".into(), to: "amt".into() },
                sql_step("SELECT region, sum(amt) AS total, count(*) AS n FROM input GROUP BY region ORDER BY total DESC -- 큰 지역부터"),
                TransformStep::AddIndex { as_name: "rank".into(), start: 1, increment: 1 },
            ],
        };
        let plan = store.plan_transform(&pipeline).unwrap();
        assert_eq!(plan.output_columns, vec!["region", "total", "n", "rank"]);
        assert_eq!(
            plan.parameters.len(),
            1,
            "the filter's parameter carries through"
        );
        let info = store.execute_transform("by_region", &pipeline).unwrap();
        assert_eq!(info.rows, 3);
        let (_, rows, _) = store
            .rows(
                "SELECT _rid, region, total, rank FROM by_region ORDER BY _rid",
                &[],
                10,
            )
            .unwrap();
        let text = |v: &str| Scalar::Text(v.into());
        assert_eq!(
            rows,
            vec![
                vec![
                    Scalar::Number(1.0),
                    text("Daegu"),
                    Scalar::Number(20.0),
                    Scalar::Number(1.0)
                ],
                vec![
                    Scalar::Number(2.0),
                    text("Seoul"),
                    Scalar::Number(17.0),
                    Scalar::Number(2.0)
                ],
                vec![
                    Scalar::Number(3.0),
                    text("Busan"),
                    Scalar::Number(9.0),
                    Scalar::Number(3.0)
                ],
            ]
        );

        // A later unpivot is probed with the SQL step's columns.
        let long = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![
                sql_step("SELECT region, amount AS a, 'x' AS b FROM input WHERE region = 'Seoul'"),
                TransformStep::UnpivotColumns {
                    columns: vec!["a".into(), "b".into()],
                    name_column: "k".into(),
                    value_column: "v".into(),
                    keep_nulls: false,
                },
            ],
        };
        assert_eq!(
            store.execute_transform("seoul_long", &long).unwrap().rows,
            4
        );

        let error = store
            .execute_transform_incremental("by_region_inc", &pipeline, None, None)
            .unwrap_err();
        assert!(error.to_string().contains("SQL 단계"), "{error}");
    }

    #[test]
    fn sql_step_reading_other_sheets_guards_its_inputs() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql(
                "sales",
                "SELECT * FROM (VALUES ('Seoul', 10), ('Busan', 3)) AS t(region, amount)",
            )
            .unwrap();
        store
            .create_table_from_sql(
                "managers",
                "SELECT * FROM (VALUES ('Seoul', 'Kim'), ('Busan', 'Lee')) AS t(region, manager)",
            )
            .unwrap();
        let sql = "SELECT i.region, m.manager, i.amount FROM input AS i JOIN Managers AS m USING (region) ORDER BY i.amount";
        assert_eq!(
            store.analyze_step_sql(sql).unwrap().tables,
            vec!["managers"]
        );
        let pipeline = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![sql_step(sql)],
        };
        let info = store.execute_transform("with_manager", &pipeline).unwrap();
        assert_eq!(info.rows, 2);
        let (_, rows, _) = store
            .rows("SELECT manager FROM with_manager ORDER BY _rid", &[], 10)
            .unwrap();
        assert_eq!(
            rows,
            vec![
                vec![Scalar::Text("Lee".into())],
                vec![Scalar::Text("Kim".into())]
            ]
        );

        // The saved list guards the result, and so does a fresh check when
        // the saved list is stale or empty.
        let saved = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![TransformStep::Sql {
                sql: sql.into(),
                tables: vec!["managers".into()],
            }],
        };
        assert_eq!(saved.required_join_tables(), vec!["managers"]);
        for p in [&saved, &pipeline] {
            let error = store.execute_transform("managers", p).unwrap_err();
            assert!(error.to_string().contains("덮어쓸 수 없습니다"), "{error}");
        }
        assert_eq!(store.table_info("managers").unwrap().rows, 2);
    }

    #[test]
    fn sql_recipe_is_one_sql_step_over_the_first_sheet_read() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql(
                "sales",
                "SELECT * FROM (VALUES ('Seoul', 10), ('Busan', 3)) AS t(region, amount)",
            )
            .unwrap();
        store
            .create_table_from_sql(
                "managers",
                "SELECT * FROM (VALUES ('Seoul', 'Kim')) AS t(region, manager)",
            )
            .unwrap();

        let sql = "SELECT s.region, m.manager FROM Sales AS s LEFT JOIN managers AS m USING (region) ORDER BY s.amount;";
        let pipeline = store.sql_recipe_pipeline(sql).unwrap();
        assert_eq!(pipeline.source_table, "sales");
        assert_eq!(
            pipeline.steps,
            vec![TransformStep::Sql {
                sql: sql.trim_end_matches(';').to_string(),
                tables: vec!["sales".into(), "managers".into()],
            }]
        );
        let info = store.execute_transform("recipe_out", &pipeline).unwrap();
        assert_eq!(info.rows, 2);

        // `SELECT *` carries the row id; the recipe leaves it out like the editor does.
        let star = store.sql_recipe_pipeline("SELECT * FROM sales").unwrap();
        let TransformStep::Sql { sql: star_sql, .. } = &star.steps[0] else {
            panic!()
        };
        assert!(star_sql.contains("EXCLUDE (_rid)"), "{star_sql}");
        assert_eq!(
            store.plan_transform(&star).unwrap().output_columns,
            vec!["region", "amount"]
        );

        assert!(store
            .sql_recipe_pipeline("SELECT 1 AS x")
            .unwrap_err()
            .to_string()
            .contains("데이터 시트를 읽는"));
        store
            .create_table_from_sql("input", "SELECT 1 AS x")
            .unwrap();
        assert!(store
            .sql_recipe_pipeline("SELECT x FROM input")
            .unwrap_err()
            .to_string()
            .contains("input"));
    }

    #[test]
    fn fill_sql_step_tables_replaces_a_stale_list() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql(
                "sales",
                "SELECT * FROM (VALUES ('Seoul', 10)) AS t(region, amount)",
            )
            .unwrap();
        store
            .create_table_from_sql(
                "managers",
                "SELECT * FROM (VALUES ('Seoul', 'Kim')) AS t(region, manager)",
            )
            .unwrap();
        let mut pipeline = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![TransformStep::Sql {
                sql: "SELECT i.*, m.manager FROM input AS i JOIN MANAGERS AS m USING (region)"
                    .into(),
                tables: vec!["old".into()],
            }],
        };
        store.fill_sql_step_tables(&mut pipeline).unwrap();
        assert_eq!(pipeline.required_join_tables(), vec!["managers"]);
    }

    #[test]
    fn sql_step_refuses_unsafe_or_unusable_statements() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql(
                "sales",
                "SELECT * FROM (VALUES ('Seoul', 10)) AS t(region, amount)",
            )
            .unwrap();
        let fails = |store: &mut DataStore, sql: &str| {
            let pipeline = TransformPipeline {
                source_table: "sales".into(),
                steps: vec![sql_step(sql)],
            };
            store.plan_transform(&pipeline).unwrap_err().to_string()
        };
        assert!(fails(&mut store, "SELECT * FROM sales").contains("_rid"));
        // DuckDB renames a repeated name, as when the SQL editor saves a sheet.
        let twice = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![sql_step("SELECT region, amount AS region FROM input")],
        };
        assert_eq!(
            store.plan_transform(&twice).unwrap().output_columns,
            vec!["region", "region_1"]
        );
        assert!(fails(&mut store, "SELECT * FROM read_csv('a.csv')").contains("테이블 함수"));
        assert!(fails(&mut store, "SELECT * FROM 'a.csv'").contains("가져오기"));
        assert!(fails(&mut store, "SELECT * FROM nowhere").contains("nowhere"));
        assert!(fails(&mut store, "SELECT getenv('HOME')").contains("getenv"));
        assert!(!fails(&mut store, "DELETE FROM sales").is_empty());
        assert!(!fails(&mut store, "SELECT 1; DROP TABLE sales").is_empty());
        assert!(fails(&mut store, "  ;").contains("비어"));
        let tail = TransformPipeline {
            source_table: "sales".into(),
            steps: vec![sql_step("SELECT region FROM input; -- x")],
        };
        // Known limit, as in run_sql_to_table: a comment after the last `;`.
        assert!(store.execute_transform("tail_out", &tail).is_err());
        assert_eq!(store.table_info("sales").unwrap().rows, 1);
    }

    #[test]
    fn sql_step_numbers_rows_in_the_statement_order() {
        let mut store = DataStore::open_in_memory().unwrap();
        store
            .create_table_from_sql("big", "SELECT range AS n FROM range(1, 300001)")
            .unwrap();
        let pipeline = TransformPipeline {
            source_table: "big".into(),
            steps: vec![sql_step("SELECT n, n % 7 AS m FROM input ORDER BY n DESC")],
        };
        assert_eq!(
            store.execute_transform("big_desc", &pipeline).unwrap().rows,
            300_000
        );
        let (_, rows, _) = store
            .rows(
                "SELECT count(*) FROM big_desc WHERE n <> 300001 - _rid",
                &[],
                1,
            )
            .unwrap();
        assert_eq!(rows, vec![vec![Scalar::Number(0.0)]]);
    }
}
