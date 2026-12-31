//! The `.cellx` project file: one ZIP holding everything a workbook needs.
//!
//! ```text
//! manifest.json   format version and app version
//! workbook.xlsx   the sheets, readable by Excel if extracted
//! bridges.json    the original bridge formulas (the xlsx holds their results)
//! pivots.json     pivot table definitions (the xlsx holds their output; memos and charts are in the xlsx)
//! pivot_charts.json which charts of the xlsx show which pivot table (left out without any)
//! slicers.json    pivot table slicers (table slicers are in the xlsx)
//! watches.json    조사식 창: the watched cells
//! dashboards.json dashboards (cards over data sheets, and references to charts and pivots)
//! quality.json    data quality rules per data sheet
//! picture_links.json  linked pictures whose cells were deleted
//! solver.json     해 찾기 models, one per sheet
//! lists.json      사용자 지정 목록 the sorts and pivot tables use
//! model.json      the data model: relationships between data sheets, measures
//! pipelines.json  saved cleaning pipelines
//! connectors.json saved data connections (no secrets)
//! transform_runs.json  cleaning run history
//! reports.json    automatic report definitions
//! data.duckdb     the data sheets
//! data.key        with a password: the key `data.duckdb` is encrypted under
//! ```
//!
//! With a password the ZIP is inside an encrypted compound file (`crypt.rs`),
//! and `data.duckdb` is the encrypted working file as it is: opening and
//! saving never write the data itself to disk.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;
use zip::write::SimpleFileOptions;

use crate::data::DataStore;
use crate::extras::ChartKind;
use crate::error::{CellxError, Result};
use crate::extras::PivotDef;
use crate::report::ReportSpec;
use crate::tempdir::WorkDir;
use crate::workbook::{BridgeCell, Workbook};
use crate::transform::TransformPipeline;

/// The entry that holds the key of an encrypted `data.duckdb`.
const DATA_KEY: &str = "data.key";

/// A named, project-persisted transformation recipe.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedPipeline {
    pub id: String,
    pub name: String,
    pub pipeline: TransformPipeline,
    /// Last processed source row ID for append-only incremental execution.
    #[serde(default)]
    pub last_incremental_source_rid: Option<i64>,
    /// Output table associated with the incremental checkpoint.
    #[serde(default)]
    pub incremental_output_table: Option<String>,
    /// `DataStore::source_signature` at the checkpoint; a mismatch means the
    /// source was replaced or edited and the next run rebuilds the output.
    #[serde(default)]
    pub incremental_source_signature: Option<String>,
    /// The Excel Power Query query this recipe was imported from, kept so the
    /// original M code and step names stay with the recipe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_query: Option<PowerQueryOrigin>,
}

/// Where an imported recipe came from (design `power-query.md` 5단계).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct PowerQueryOrigin {
    /// The query's name in the workbook.
    pub query: String,
    /// The query's M code as written.
    pub m_code: String,
    /// For each step of the recipe, the M step name(s) it came from (joined
    /// with ", "); empty for steps CellX added (renaming source columns).
    #[serde(default)]
    pub step_names: Vec<String>,
    /// The first M step that could not be converted; it and the steps after
    /// it are only in `m_code`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<String>,
}

/// A reusable local file source. Paths are intentionally local to the machine
/// and are never uploaded or resolved through a remote service.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedConnector {
    pub id: String,
    pub name: String,
    pub path: String,
    pub table_name: String,
    pub locale: String,
    /// Schema snapshot captured from the source file, used to prevent accidental refresh drift.
    #[serde(default)]
    pub schema: Vec<(String, String)>,
    /// Content fingerprint of the source at the last successful import.
    #[serde(default)]
    pub fingerprint: String,
    /// For an xlsx, xls or ods source: the worksheet (`None`: the first).
    #[serde(default)]
    pub sheet: Option<String>,
    /// For an xlsx, xls or ods source: row 1 holds the column names.
    #[serde(default = "default_true")]
    pub header: bool,
    /// Connector backend. Missing values in old projects are treated as local files.
    #[serde(default = "default_connector_source")]
    pub source_type: String,
    /// JSON array path for REST API responses.
    #[serde(default)]
    pub query: Option<String>,
    /// Key in the OS credential store; never stores the secret itself.
    #[serde(default)]
    pub credential_ref: Option<String>,
    /// Refresh the data sheet every this many minutes while the project is
    /// open (`None`: only when asked).
    #[serde(default)]
    pub refresh_minutes: Option<u32>,
    /// For a database connection: refresh by fetching only the rows whose
    /// value in this column is larger than the largest already imported, and
    /// adding them (`None`: fetch everything again).
    #[serde(default)]
    pub incremental_key: Option<String>,
    /// For a folder connection (`local_folder`, `path` is the folder): the
    /// file name pattern, such as `*.csv`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    /// For a folder connection: the text encoding of its CSV files (`None`:
    /// detected file by file).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
    /// For a folder connection: also read the files of its subfolders.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recursive: bool,
}

fn default_connector_source() -> String { "local_file".into() }

fn default_true() -> bool {
    true
}

/// Persisted summary of a transformation execution. Large result data stays in DuckDB;
/// this record stores only metadata needed for history and reruns.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedTransformRun {
    pub id: String,
    pub pipeline_id: String,
    pub output_table: String,
    /// Exact recipe used by this run, retained so a rerun is reproducible.
    #[serde(default)]
    pub pipeline: Option<TransformPipeline>,
    pub status: String,
    pub phase: String,
    #[serde(default)]
    pub incremental: bool,
    pub result_rows: Option<u64>,
    pub error: Option<String>,
    pub started_at_ms: u64,
    pub finished_at_ms: Option<u64>,
}

/// Version 2 added model pivots and measure cards. Version 3 prevents older
/// readers from silently discarding dashboard filters when saving a project.
/// Version 4 does the same for what came after 0.1.1: timelines, 값 표시 형식,
/// calculated fields and subtotals of pivots, pivot charts, solver models and watches, and
/// objects with 개체 인쇄 off.
/// Version 5 keeps older readers from opening a protected project as an
/// empty data store and silently dropping its data sheets on the next save.
pub const FORMAT_VERSION: u32 = 5;

/// Write the oldest format that preserves every feature in the workbook.
pub fn format_version_for(wb: &Workbook) -> u32 {
    let encrypted_data = wb.password().is_some() && wb.data_store().table_names().map_or(true, |tables| !tables.is_empty());
    format_version_for_storage(wb, encrypted_data)
}

fn format_version_for_storage(wb: &Workbook, encrypted_data: bool) -> u32 {
    if encrypted_data {
        return 5;
    }
    // An older CellX would drop these, or fail on a value it does not know.
    let new_in_pivots = wb
        .pivots()
        .iter()
        .any(|p| !p.calculated.is_empty() || !p.subtotals.is_empty() || !p.collapsed.is_empty() || p.values.iter().any(|v| v.show_as.is_some()));
    if wb.kept.matters() || wb.has_title_columns() || !wb.saved_lists().is_empty() || wb.has_timelines() || wb.has_unprinted_objects() || !wb.threads.is_empty() || new_in_pivots || !wb.solver_models().is_empty() || !wb.saved_watches().is_empty() || wb.has_pivot_charts() || wb.has_page_views() || !wb.ignored_errors().is_empty() || !wb.linked_pictures().is_empty() {
        return 4;
    }
    if crate::cell_format::needs_new_format(&wb.model().workbook.styles) || !wb.model().workbook.rich_strings.is_empty() {
        return 4;
    }
    // Stock and funnel charts would be left out, and treemaps with their file.
    if wb.charts.iter().any(|c| c.kind.stock() || matches!(c.kind, ChartKind::Funnel | ChartKind::Treemap)) {
        return 4;
    }
    if wb.dashboards.iter().any(|d| !d.filters.is_empty()) {
        return 3;
    }
    let model_pivot = wb.pivots().iter().any(|p| matches!(p.source, crate::extras::PivotSource::Model));
    let measure_card = wb.dashboards.iter().flat_map(|d| d.items.iter()).any(|i| {
        matches!(&i.widget, crate::dashboard::Widget::Card { measure: Some(_), .. })
    });
    if model_pivot || measure_card { 2 } else { 1 }
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    format: String,
    format_version: u32,
    app_version: String,
}

#[derive(Serialize, Deserialize)]
struct StoredBridge {
    sheet: u32,
    row: i32,
    col: i32,
    formula: String,
}

/// A fresh working directory. Nothing removes it: use [`WorkDir`] for one that
/// goes when it is no longer needed.
pub fn new_work_dir() -> Result<PathBuf> {
    let dir = crate::tempdir::root().join(crate::tempdir::unique_name());
    crate::tempdir::create_private(&dir)?;
    Ok(dir)
}

pub fn save_project(wb: &mut Workbook, path: &Path) -> Result<()> {
    save_project_with_assets(wb, path, &[], &[])
}

pub fn save_project_with_pipelines(wb: &mut Workbook, path: &Path, pipelines: &[SavedPipeline]) -> Result<()> {
    save_project_with_assets(wb, path, pipelines, &[])
}

pub fn save_project_with_assets(
    wb: &mut Workbook,
    path: &Path,
    pipelines: &[SavedPipeline],
    connectors: &[SavedConnector],
) -> Result<()> {
    save_project_with_execution_history(wb, path, pipelines, connectors, &[])
}

pub fn save_project_with_execution_history(
    wb: &mut Workbook,
    path: &Path,
    pipelines: &[SavedPipeline],
    connectors: &[SavedConnector],
    transform_runs: &[SavedTransformRun],
) -> Result<()> {
    let assets = ProjectAssets {
        pipelines: pipelines.to_vec(),
        connectors: connectors.to_vec(),
        transform_runs: transform_runs.to_vec(),
        reports: Vec::new(),
        power_query: None,
    };
    save_project_assets(wb, path, &assets)
}

/// Everything a project keeps beside the workbook itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectAssets {
    pub pipelines: Vec<SavedPipeline>,
    pub connectors: Vec<SavedConnector>,
    pub transform_runs: Vec<SavedTransformRun>,
    pub reports: Vec<ReportSpec>,
    /// The Power Query queries of the xlsx the project came from
    /// (`power_query.json`), so 데이터 → Power Query 가져오기 still works
    /// after saving as a project.
    pub power_query: Option<crate::powerquery::Mashup>,
}

// Reuse the compressed database only after an exact streaming comparison.
// Neither timestamps nor an untrusted manifest are sufficient proof of equality.
fn unchanged_database(path: &Path, data: &Path) -> Result<Option<zip::ZipArchive<File>>> {
    let mut old = zip_err(zip::ZipArchive::new(File::open(path)?))?;
    {
        let mut entry = zip_err(old.by_name("data.duckdb"))?;
        let mut current = File::open(data)?;
        if entry.size() != current.metadata()?.len() || entry.compression() != zip::CompressionMethod::Deflated {
            return Ok(None);
        }
        let mut a = vec![0; 256 * 1024];
        let mut b = vec![0; a.len()];
        loop {
            let n = current.read(&mut a)?;
            if n == 0 {
                if entry.read(&mut b[..1])? != 0 { return Ok(None); }
                break;
            }
            entry.read_exact(&mut b[..n])?;
            if a[..n] != b[..n] { return Ok(None); }
        }
    }
    Ok(Some(old))
}

pub fn save_project_assets(wb: &mut Workbook, path: &Path, assets: &ProjectAssets) -> Result<()> {
    let password = wb.password().cloned();
    // A protected project without data sheets has no data file.
    let has_data = password.is_none() || !wb.data().table_names()?.is_empty();
    if has_data && wb.data_path().is_none() {
        wb.persist_data_to_work_dir()?;
    }
    wb.recalc()?;
    let data_path = if has_data {
        wb.data().checkpoint()?;
        let path = wb.data_path().map(Path::to_path_buf);
        Some(path.ok_or_else(|| CellxError::Project("데이터 파일 위치가 없습니다".into()))?)
    } else {
        None
    };
    if let Some(password) = password {
        // The data file is encrypted already and the package again, so
        // nothing of it reaches the disk as it is.
        return crate::crypt::write_sealed_file(path, &password, false, |out| write_project(wb, path, assets, data_path.as_deref(), out));
    }
    let tmp = path.with_extension("cellx-tmp");
    write_project(wb, path, assets, data_path.as_deref(), File::create(&tmp)?)?.sync_all()?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Writes the project's zip to `out`. `path` is the file it will replace.
fn write_project<W: Write + Seek>(wb: &mut Workbook, path: &Path, assets: &ProjectAssets, data_path: Option<&Path>, out: W) -> Result<W> {
    let ProjectAssets { pipelines, connectors, transform_runs, reports, power_query } = assets;
    let protected = wb.password().is_some();
    let mut zip = zip::ZipWriter::new(out);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    {

        let manifest = Manifest {
            format: "cellx".into(),
            format_version: format_version_for_storage(wb, protected && data_path.is_some()),
            app_version: env!("CARGO_PKG_VERSION").into(),
        };
        zip_err(zip.start_file("manifest.json", opts))?;
        zip.write_all(&serde_json::to_vec_pretty(&manifest).map_err(json_err)?)?;

        let xlsx = wb.xlsx_bytes()?;
        zip_err(zip.start_file("workbook.xlsx", opts))?;
        zip.write_all(&xlsx)?;

        if let Some(treemaps) = wb.saved_treemaps() {
            zip_err(zip.start_file("treemaps.json", opts))?;
            zip.write_all(&serde_json::to_vec_pretty(&treemaps).map_err(json_err)?)?;
        }

        zip_err(zip.start_file("pivots.json", opts))?;
        zip.write_all(&serde_json::to_vec_pretty(&wb.pivots()).map_err(json_err)?)?;

        let links = wb.pivot_chart_links();
        if !links.is_empty() {
            zip_err(zip.start_file("pivot_charts.json", opts))?;
            zip.write_all(&serde_json::to_vec_pretty(&links).map_err(json_err)?)?;
        }

        zip_err(zip.start_file("slicers.json", opts))?;
        zip.write_all(&serde_json::to_vec_pretty(&wb.pivot_slicers()).map_err(json_err)?)?;

        zip_err(zip.start_file("watches.json", opts))?;
        zip.write_all(&serde_json::to_vec_pretty(wb.saved_watches()).map_err(json_err)?)?;

        zip_err(zip.start_file("dashboards.json", opts))?;
        zip.write_all(&serde_json::to_vec_pretty(&wb.dashboards()).map_err(json_err)?)?;

        zip_err(zip.start_file("quality.json", opts))?;
        zip.write_all(&serde_json::to_vec_pretty(&wb.all_quality_rules()).map_err(json_err)?)?;

        let broken = wb.broken_picture_links();
        if !broken.is_empty() {
            zip_err(zip.start_file("picture_links.json", opts))?;
            zip.write_all(&serde_json::to_vec_pretty(&broken).map_err(json_err)?)?;
        }

        zip_err(zip.start_file("solver.json", opts))?;
        zip.write_all(&serde_json::to_vec_pretty(wb.solver_models()).map_err(json_err)?)?;

        let lists = wb.saved_lists();
        if !lists.is_empty() {
            zip_err(zip.start_file("lists.json", opts))?;
            zip.write_all(&serde_json::to_vec_pretty(&lists).map_err(json_err)?)?;
        }

        zip_err(zip.start_file("model.json", opts))?;
        zip.write_all(&serde_json::to_vec_pretty(wb.data_model()).map_err(json_err)?)?;

        zip_err(zip.start_file("pipelines.json", opts))?;
        zip.write_all(&serde_json::to_vec_pretty(pipelines).map_err(json_err)?)?;

        zip_err(zip.start_file("connectors.json", opts))?;
        zip.write_all(&serde_json::to_vec_pretty(connectors).map_err(json_err)?)?;

        zip_err(zip.start_file("transform_runs.json", opts))?;
        zip.write_all(&serde_json::to_vec_pretty(transform_runs).map_err(json_err)?)?;

        zip_err(zip.start_file("reports.json", opts))?;
        zip.write_all(&serde_json::to_vec_pretty(reports).map_err(json_err)?)?;

        if let Some(mashup) = power_query {
            let saved = crate::powerquery::SavedMashup::from(mashup);
            zip_err(zip.start_file("power_query.json", opts))?;
            zip.write_all(&serde_json::to_vec_pretty(&saved).map_err(json_err)?)?;
        }

        let bridges: Vec<StoredBridge> = wb
            .bridges()
            .iter()
            .map(|((sheet, row, col), b)| StoredBridge {
                sheet: *sheet,
                row: *row,
                col: *col,
                formula: b.formula.clone(),
            })
            .collect();
        zip_err(zip.start_file("bridges.json", opts))?;
        zip.write_all(&serde_json::to_vec_pretty(&bridges).map_err(json_err)?)?;

        if let Some(data_path) = data_path {
            if protected {
                // The working file as it is, encrypted, and its key.
                let key = wb.data_store().file_key().cloned();
                let key = key.ok_or_else(|| CellxError::Encryption("데이터 파일이 암호화되어 있지 않습니다".into()))?;
                zip_err(zip.start_file(DATA_KEY, opts))?;
                zip.write_all(key.as_str().as_bytes())?;
                // Encrypted data does not compress.
                zip_err(zip.start_file("data.duckdb", opts.compression_method(zip::CompressionMethod::Stored).large_file(true)))?;
                std::io::copy(&mut File::open(data_path)?, &mut zip)?;
            } else if let Ok(Some(mut old)) = unchanged_database(path, data_path) {
                zip_err(zip.raw_copy_file(zip_err(old.by_name("data.duckdb"))?))?;
            } else {
                zip_err(zip.start_file("data.duckdb", opts.large_file(true)))?;
                let mut f = File::open(data_path)?;
                std::io::copy(&mut f, &mut zip)?;
            }
        }
    }
    zip_err(zip.finish())
}

pub fn open_project(path: &Path) -> Result<Workbook> {
    Ok(open_project_with_assets(path)?.0)
}

pub fn open_project_with_pipelines(path: &Path) -> Result<(Workbook, Vec<SavedPipeline>)> {
    let (wb, pipelines, _) = open_project_with_assets(path)?;
    Ok((wb, pipelines))
}

pub fn open_project_with_assets(path: &Path) -> Result<(Workbook, Vec<SavedPipeline>, Vec<SavedConnector>)> {
    let (wb, pipelines, connectors, _) = open_project_with_execution_history(path)?;
    Ok((wb, pipelines, connectors))
}

pub fn open_project_with_execution_history(path: &Path) -> Result<(Workbook, Vec<SavedPipeline>, Vec<SavedConnector>, Vec<SavedTransformRun>)> {
    let (wb, assets) = open_project_assets(path)?;
    Ok((wb, assets.pipelines, assets.connectors, assets.transform_runs))
}

pub fn open_project_assets(path: &Path) -> Result<(Workbook, ProjectAssets)> {
    open_project_with_password(path, None)
}

/// Opens a project that may be encrypted ([`CellxError::PasswordRequired`]
/// without the password). The password is kept for saving.
pub fn open_project_with_password(path: &Path, password: Option<&str>) -> Result<(Workbook, ProjectAssets)> {
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Book1".into());
    if !crate::crypt::file_is_compound(path) {
        return read_project(zip_err(zip::ZipArchive::new(File::open(path)?))?, name, false);
    }
    let package = crate::crypt::open_package(path, password)?
        .ok_or_else(|| CellxError::Project("프로젝트 파일이 아닙니다".into()))?;
    let zip = zip_err(zip::ZipArchive::new(package))?;
    // The reader's own messages could quote the decrypted files.
    let (mut wb, assets) = read_project(zip, name, true).map_err(|e| match e {
        CellxError::Io(e) => CellxError::Io(e),
        _ => CellxError::Project("복호화한 내용을 프로젝트로 읽지 못했습니다".into()),
    })?;
    // Its data store is a protected one already.
    wb.password = password.map(crate::crypt::Password::new);
    Ok((wb, assets))
}

fn read_project<R: Read + Seek>(mut zip: zip::ZipArchive<R>, name: String, protected: bool) -> Result<(Workbook, ProjectAssets)> {

    let manifest: Manifest = serde_json::from_slice(&read_entry(&mut zip, "manifest.json")?).map_err(json_err)?;
    if manifest.format != "cellx" || manifest.format_version > FORMAT_VERSION {
        return Err(CellxError::Project(format!(
            "지원하지 않는 프로젝트 형식입니다 (버전 {})",
            manifest.format_version
        )));
    }

    let xlsx = read_entry(&mut zip, "workbook.xlsx")?;
    let (model, sheets) = crate::workbook::model_and_sheets(&xlsx, &name)?;

    let (store, data_path) = if protected {
        let has = |zip: &zip::ZipArchive<R>, wanted: &str| zip.file_names().any(|name| name.is_ok_and(|n| n == wanted));
        if !has(&zip, "data.duckdb") {
            (DataStore::open_in_memory_protected()?, None)
        } else if !has(&zip, DATA_KEY) {
            // Encrypted by something else: unpacking it would put the data on disk.
            return Err(CellxError::Project("데이터 파일의 키가 없습니다".into()));
        } else {
            let key = crate::duck_secure::FileKey::parse(&Zeroizing::new(read_entry(&mut zip, DATA_KEY)?))?;
            let dir = WorkDir::new()?;
            let data_path = dir.path().join("data.duckdb");
            // Still encrypted under its own key.
            extract_entry(&mut zip, "data.duckdb", &data_path)?;
            (DataStore::open_encrypted(&data_path, dir, key)?, Some(data_path))
        }
    } else {
        let dir = WorkDir::new()?;
        let data_path = dir.path().join("data.duckdb");
        // The data file goes straight to disk, whatever its size: it is opened
        // from there anyway, and going through memory only cost RAM.
        extract_entry(&mut zip, "data.duckdb", &data_path)?;
        (DataStore::open_in_work_dir(&data_path, dir)?, Some(data_path))
    };

    let stored: Vec<StoredBridge> = serde_json::from_slice(&read_entry(&mut zip, "bridges.json")?).map_err(json_err)?;
    let mut bridges = BTreeMap::new();
    for b in stored {
        bridges.insert(
            (b.sheet, b.row, b.col),
            BridgeCell { formula: b.formula, rewritten: None, error: None },
        );
    }

    let mut wb = Workbook::from_model(model, store, data_path)?;
    wb.set_bridges(bridges);
    wb.import_extras_with(&xlsx, &sheets);
    if let Ok(bytes) = read_entry(&mut zip, "treemaps.json") {
        wb.restore_treemaps(serde_json::from_slice(&bytes).map_err(json_err)?);
    }
    // Projects before the watch window have no watches.json.
    if let Ok(bytes) = read_entry(&mut zip, "watches.json") {
        wb.set_watches(serde_json::from_slice(&bytes).map_err(json_err)?);
    }
    // Dashboards and quality rules came later than the format; older projects lack them.
    if let Ok(bytes) = read_entry(&mut zip, "dashboards.json") {
        wb.set_dashboards(serde_json::from_slice(&bytes).map_err(json_err)?);
    }
    if let Ok(bytes) = read_entry(&mut zip, "quality.json") {
        wb.set_all_quality_rules(serde_json::from_slice(&bytes).map_err(json_err)?);
    }
    if let Ok(bytes) = read_entry(&mut zip, "picture_links.json") {
        let links: Vec<crate::linked_picture::BrokenPictureLink> = serde_json::from_slice(&bytes).map_err(json_err)?;
        wb.restore_broken_picture_links(&links);
    }
    // Projects before 해 찾기 have no solver.json.
    if let Ok(bytes) = read_entry(&mut zip, "solver.json") {
        wb.set_solver_models(serde_json::from_slice(&bytes).map_err(json_err)?);
    }
    // Projects before the data model have no model.json: an empty model.
    if let Ok(bytes) = read_entry(&mut zip, "model.json") {
        wb.set_data_model(serde_json::from_slice(&bytes).map_err(json_err)?);
    }
    if let Ok(bytes) = read_entry(&mut zip, "lists.json") {
        wb.set_saved_lists(serde_json::from_slice(&bytes).map_err(json_err)?);
    }
    // Older projects have no pivots.json.
    if let Ok(bytes) = read_entry(&mut zip, "pivots.json") {
        let pivots: Vec<PivotDef> = serde_json::from_slice(&bytes).map_err(json_err)?;
        wb.set_pivots(pivots);
        let links: Vec<crate::pivotchart::PivotChartLink> = match read_entry(&mut zip, "pivot_charts.json") {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(json_err)?,
            Err(_) => Vec::new(),
        };
        wb.set_pivot_chart_links(&links);
        // Pivot slicers refer to the pivots by id: those of pivots.json, not the
        // ones read from the xlsx. Projects before pivot slicers have none.
        let slicers = match read_entry(&mut zip, "slicers.json") {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(json_err)?,
            Err(_) => Vec::new(),
        };
        wb.set_pivot_slicers(slicers);
    }
    wb.recalc()?;
    // Older projects may not contain pipelines, connectors, or run history.
    let pipelines = if zip.file_names().any(|name| name.is_ok_and(|entry| entry == "pipelines.json")) {
        serde_json::from_slice(&read_entry(&mut zip, "pipelines.json")?).map_err(json_err)?
    } else {
        Vec::new()
    };
    let connectors = if zip.file_names().any(|name| name.is_ok_and(|entry| entry == "connectors.json")) {
        serde_json::from_slice(&read_entry(&mut zip, "connectors.json")?).map_err(json_err)?
    } else {
        Vec::new()
    };
    let transform_runs = if zip.file_names().any(|name| name.is_ok_and(|entry| entry == "transform_runs.json")) {
        serde_json::from_slice(&read_entry(&mut zip, "transform_runs.json")?).map_err(json_err)?
    } else {
        Vec::new()
    };
    // Projects before automatic reports have no reports.json.
    let reports = if zip.file_names().any(|name| name.is_ok_and(|entry| entry == "reports.json")) {
        serde_json::from_slice(&read_entry(&mut zip, "reports.json")?).map_err(json_err)?
    } else {
        Vec::new()
    };
    // Only projects saved from an xlsx with queries have power_query.json; one
    // that cannot be read only means no import is offered.
    let power_query = if zip.file_names().any(|name| name.is_ok_and(|entry| entry == "power_query.json")) {
        read_entry(&mut zip, "power_query.json")
            .ok()
            .and_then(|bytes| serde_json::from_slice::<crate::powerquery::SavedMashup>(&bytes).ok())
            .and_then(|saved| saved.into_mashup().ok())
            .filter(|m| !m.queries.is_empty())
    } else {
        None
    };
    Ok((wb, ProjectAssets { pipelines, connectors, transform_runs, reports, power_query }))
}

/// Only the report definitions of a project, without unpacking its data:
/// for naming a run that could not take the project, and for schedules.
pub fn read_reports(path: &Path) -> Result<Vec<ReportSpec>> {
    if crate::crypt::file_is_compound(path) {
        return Err(CellxError::PasswordRequired);
    }
    let mut zip = zip_err(zip::ZipArchive::new(File::open(path)?))?;
    if !zip.file_names().any(|name| name.is_ok_and(|entry| entry == "reports.json")) {
        return Ok(Vec::new());
    }
    serde_json::from_slice(&read_entry(&mut zip, "reports.json")?).map_err(json_err)
}

// Upper bounds for untrusted project archives. These limits are intentionally
// generous for normal workbooks while preventing oversized allocations and
// decompression bombs from exhausting the application process.
const MAX_PROJECT_ENTRY_SIZE: u64 = 2 * 1024 * 1024 * 1024;
const MAX_PROJECT_TOTAL_SIZE: u64 = 4 * 1024 * 1024 * 1024;

/// Unpacks an entry into a file, checking that it is as large as the archive
/// says. A partial file is removed on failure (a full disk, for one).
fn extract_entry<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, name: &str, to: &Path) -> Result<()> {
    let mut entry = zip_err(zip.by_name(name))?;
    let declared = entry.size();
    let result = (|| -> Result<()> {
        let mut out = std::io::BufWriter::with_capacity(1 << 20, File::create(to)?);
        let written = std::io::copy(&mut (&mut entry).take(declared.saturating_add(1)), &mut out)?;
        out.flush()?;
        if written != declared {
            return Err(CellxError::Project(format!("프로젝트 항목 크기가 올바르지 않습니다: {name}")));
        }
        Ok(())
    })();
    if result.is_err() {
        std::fs::remove_file(to).ok();
    }
    result
}

/// Reads a small entry (manifest, workbook, JSON) into memory. The data file
/// is not one of them: it is unpacked to disk and not counted here.
fn read_entry<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, name: &str) -> Result<Vec<u8>> {
    let mut total_size = 0u64;
    for index in 0..zip.len() {
        let e = zip_err(zip.by_index(index))?;
        if e.name().is_ok_and(|n| n == "data.duckdb") {
            continue;
        }
        let size = e.size();
        total_size = total_size.checked_add(size)
            .ok_or_else(|| CellxError::Project("프로젝트 압축 해제 크기가 너무 큽니다".into()))?;
    }
    if total_size > MAX_PROJECT_TOTAL_SIZE {
        return Err(CellxError::Project("프로젝트 전체 압축 해제 크기가 허용 한도를 초과했습니다".into()));
    }

    let entry = zip_err(zip.by_name(name))?;
    let declared_size = entry.size();
    if declared_size > MAX_PROJECT_ENTRY_SIZE {
        return Err(CellxError::Project(format!(
            "프로젝트 항목 크기가 허용 한도를 초과했습니다: {name}"
        )));
    }
    let capacity = usize::try_from(declared_size)
        .map_err(|_| CellxError::Project("프로젝트 항목 크기를 처리할 수 없습니다".into()))?;
    let mut buf = Vec::with_capacity(capacity);
    entry.take(MAX_PROJECT_ENTRY_SIZE + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_PROJECT_ENTRY_SIZE || buf.len() as u64 != declared_size {
        return Err(CellxError::Project(format!(
            "프로젝트 항목 크기가 올바르지 않습니다: {name}"
        )));
    }
    Ok(buf)
}

fn zip_err<T>(r: std::result::Result<T, zip::result::ZipError>) -> Result<T> {
    r.map_err(|e| CellxError::Project(e.to_string()))
}

fn json_err(e: serde_json::Error) -> CellxError {
    CellxError::Project(e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Scalar;

    #[test]
    fn interrupted_project_write_leaves_last_complete_workbook_readable() {
        let path = new_work_dir().unwrap().join("recover.cellx");
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 1, 1, "complete").unwrap();
        save_project(&mut wb, &path).unwrap();
        // Simulate process loss after opening the temporary archive and before rename.
        std::fs::write(path.with_extension("cellx-tmp"), b"PK").unwrap();
        assert_eq!(open_project(&path).unwrap().input(0, 1, 1).unwrap(), "complete");
        wb.set_input(0, 1, 1, "next").unwrap();
        save_project(&mut wb, &path).unwrap();
        assert_eq!(open_project(&path).unwrap().input(0, 1, 1).unwrap(), "next");
    }

    #[test]
    fn repeated_save_reuses_only_identical_database_bytes() {
        let path = new_work_dir().unwrap().join("repeat.cellx");
        let mut wb = Workbook::new().unwrap();
        wb.data().create_table_from_sql("facts", "SELECT 1 AS amount").unwrap();
        save_project(&mut wb, &path).unwrap();
        assert!(unchanged_database(&path, wb.data_path().unwrap()).unwrap().is_some());
        wb.set_input(0, 1, 1, "=SUM(facts[amount])").unwrap();
        save_project(&mut wb, &path).unwrap();
        assert_eq!(open_project(&path).unwrap().value(0, 1, 1).unwrap(), Scalar::Number(1.0));
        wb.update_data_cell("facts", 1, "amount", "17").unwrap();
        wb.data().checkpoint().unwrap();
        assert!(unchanged_database(&path, wb.data_path().unwrap()).unwrap().is_none());
        save_project(&mut wb, &path).unwrap();
        assert_eq!(open_project(&path).unwrap().value(0, 1, 1).unwrap(), Scalar::Number(17.0));
    }

    #[test]
    fn project_round_trip() {
        let mut wb = Workbook::new().unwrap();
        wb.data()
            .create_table_from_sql("sales", "SELECT * FROM (VALUES ('a', 1.5::DOUBLE), ('b', 2.5)) AS t(k, v)")
            .unwrap();
        wb.set_input(0, 1, 1, "=SUM(sales[v])").unwrap();
        wb.set_input(0, 1, 2, "=A1*10").unwrap();
        let dir = new_work_dir().unwrap();
        let path = dir.join("book.cellx");
        let saved_pipeline = SavedPipeline {
            id: "pipeline-1".into(),
            name: "Clean sales".into(),
            pipeline: TransformPipeline {
                source_table: "sales".into(),
                steps: vec![],
            },
            last_incremental_source_rid: Some(2),
            incremental_output_table: Some("clean_sales".into()),
            incremental_source_signature: None,
            power_query: None,
        };
        let saved_connector = SavedConnector {
            id: "connector-1".into(),
            name: "Sales source".into(),
            path: "/local/sales.csv".into(),
            table_name: "sales".into(),
            locale: "ko-KR".into(),
            schema: vec![("region".into(), "VARCHAR".into()), ("amount".into(), "DOUBLE".into())],
            fingerprint: "123:456".into(),
            sheet: None,
            header: true,
            source_type: "local_file".into(),
            query: None,
            credential_ref: None,
            refresh_minutes: Some(15),
            incremental_key: Some("id".into()),
            pattern: None,
            encoding: None,
            recursive: false,
        };
        let saved_run = SavedTransformRun {
            id: "transform-1".into(),
            pipeline_id: "pipeline-1".into(),
            output_table: "clean_sales".into(),
            pipeline: Some(saved_pipeline.pipeline.clone()),
            status: "completed".into(),
            phase: "완료".into(),
            incremental: true,
            result_rows: Some(2),
            error: None,
            started_at_ms: 1_700_000_000_000,
            finished_at_ms: Some(1_700_000_001_000),
        };
        let dashboard = wb
            .save_dashboard(crate::dashboard::Dashboard {
                id: 0,
                name: "요약".into(),
                filters: vec![crate::dashboard::DashboardFilter::Range {
                    kind: crate::dashboard::RangeKind::Number,
                    column: "v".into(),
                    from: Some("1".into()),
                    to: None,
                }],
                items: vec![crate::dashboard::DashboardItem {
                    widget: crate::dashboard::Widget::Card {
                        title: "합계".into(),
                        table: "sales".into(),
                        column: Some("v".into()),
                        aggregate: crate::dashboard::CardAggregate::Sum,
                        filter: None,
                        prefix: String::new(),
                        suffix: String::new(),
                        decimals: 0,
                        measure: None,
                    },
                    span: 2,
                }],
            })
            .unwrap();
        let rules = vec![crate::quality::QualityRule::NotEmpty { column: "v".into() }];
        wb.set_quality_rules("sales", rules.clone());
        wb.data()
            .create_table_from_sql("keys", "SELECT * FROM (VALUES ('a', '가'), ('b', '나')) AS t(k, name)")
            .unwrap();
        let relationship = wb.add_relationship("sales", "k", "keys", "k").unwrap();
        save_project_with_execution_history(
            &mut wb,
            &path,
            &[saved_pipeline.clone()],
            &[saved_connector.clone()],
            &[saved_run.clone()],
        ).unwrap();

        let (mut reopened, pipelines, connectors, runs) = open_project_with_execution_history(&path).unwrap();
        assert_eq!(pipelines, vec![saved_pipeline]);
        assert_eq!(connectors, vec![saved_connector]);
        assert_eq!(runs, vec![saved_run]);
        assert_eq!(reopened.dashboards(), vec![dashboard]);
        assert_eq!(reopened.quality_rules("SALES"), rules);
        assert_eq!(reopened.data_model().relationships, vec![relationship]);
        assert!(reopened.relationship_states().unwrap()[0].status.is_ok());
        assert_eq!(reopened.model_join("sales", &["keys"]).unwrap().tables, vec!["sales", "keys"]);
        assert_eq!(reopened.value(0, 1, 2).unwrap(), Scalar::Number(40.0));
        assert_eq!(reopened.input(0, 1, 1).unwrap(), "=SUM(sales[v])");
        // The data sheet came back and the bridge still works against it.
        reopened.update_data_cell("sales", 1, "v", "10").unwrap();
        assert_eq!(reopened.value(0, 1, 1).unwrap(), Scalar::Number(12.5));
    }

    /// A project saved before the data model (no model.json) opens with an empty model.
    fn manifest_version(path: &Path) -> u32 {
        let mut zip = zip::ZipArchive::new(File::open(path).unwrap()).unwrap();
        let m: Manifest = serde_json::from_slice(&read_entry(&mut zip, "manifest.json").unwrap()).unwrap();
        m.format_version
    }

    #[test]
    fn only_protected_data_sheets_require_format_five() {
        let dir = WorkDir::new().unwrap();
        let path = dir.path().join("versions.cellx");
        let mut wb = Workbook::new().unwrap();
        wb.data().create_table_from_sql("items", "SELECT 1 AS id").unwrap();
        save_project(&mut wb, &path).unwrap();
        assert_eq!(manifest_version(&path), 1);

        let protected_version = || {
            let package = crate::crypt::open_package(&path, Some("암호")).unwrap().unwrap();
            let mut zip = zip::ZipArchive::new(package).unwrap();
            let manifest: Manifest = serde_json::from_slice(&read_entry(&mut zip, "manifest.json").unwrap()).unwrap();
            manifest.format_version
        };
        wb.set_password(Some(crate::crypt::Password::new("암호"))).unwrap();
        wb.add_watches(0, crate::workbook::CellRange { r0: 1, c0: 1, r1: 1, c1: 1 }).unwrap();
        save_project(&mut wb, &path).unwrap();
        assert_eq!(protected_version(), 5);
        let (mut back, _) = open_project_with_password(&path, Some("암호")).unwrap();
        assert_eq!(back.data().table_info("items").unwrap().rows, 1);
        back.drop_table("items").unwrap();
        assert_eq!(format_version_for(&back), 4);
        save_project(&mut back, &path).unwrap();
        assert_eq!(protected_version(), 4);
    }

    #[test]
    fn even_inactive_dashboard_filters_require_format_three() {
        use crate::dashboard::{Dashboard, DashboardFilter};
        let mut wb = Workbook::new().unwrap();
        let path = new_work_dir().unwrap().join("filtered.cellx");
        let mut dashboard = wb
            .save_dashboard(Dashboard {
                id: 0,
                name: "d".into(),
                items: vec![],
                filters: vec![DashboardFilter::Values {
                    column: "city".into(),
                    values: vec![],
                }],
            })
            .unwrap();
        save_project(&mut wb, &path).unwrap();
        assert_eq!(manifest_version(&path), 3);
        assert_eq!(
            open_project(&path).unwrap().dashboards(),
            vec![dashboard.clone()]
        );
        dashboard.filters.clear();
        wb.save_dashboard(dashboard).unwrap();
        save_project(&mut wb, &path).unwrap();
        assert_eq!(manifest_version(&path), 1);
    }

    #[test]
    fn work_dirs_made_at_the_same_time_differ() {
        let make = || (0..500).map(|_| new_work_dir().unwrap()).collect::<Vec<_>>();
        let threads: Vec<_> = (0..4).map(|_| std::thread::spawn(make)).collect();
        let all: Vec<PathBuf> = threads.into_iter().flat_map(|t| t.join().unwrap()).collect();
        let different: std::collections::HashSet<&PathBuf> = all.iter().collect();
        assert_eq!(different.len(), all.len());
        all.iter().for_each(|d| drop(std::fs::remove_dir(d)));
    }

    #[test]
    fn data_model_pivots_need_format_version_2() {
        use crate::extras::{Aggregate, PivotSource};
        let mut wb = crate::objects::tests::model_book();
        let dir = new_work_dir().unwrap();
        let path = dir.join("model.cellx");
        save_project(&mut wb, &path).unwrap();
        assert_eq!(manifest_version(&path), 1);

        let p = crate::objects::tests::model_pivot(&["customers[region]"], None, &[("sales[cid]", Aggregate::CountDistinct)], 1);
        wb.save_pivot(p, false).unwrap();
        save_project(&mut wb, &path).unwrap();
        assert_eq!(manifest_version(&path), 2);
        let mut back = open_project(&path).unwrap();
        let p = back.pivots().pop().unwrap();
        assert_eq!(p.source, PivotSource::Model);
        assert_eq!(p.values[0].agg, Aggregate::CountDistinct);
        assert_eq!(back.data_model().relationships.len(), 2);
        back.refresh_pivots().unwrap();
        assert_eq!(back.value(0, 2, 1).unwrap().display(), "부산");

        // A newer format than this version knows is refused.
        let newer = dir.join("newer.cellx");
        {
            let mut src = zip::ZipArchive::new(File::open(&path).unwrap()).unwrap();
            let mut out = zip::ZipWriter::new(File::create(&newer).unwrap());
            for i in 0..src.len() {
                let entry = src.by_index_raw(i).unwrap();
                if entry.name().is_ok_and(|n| n != "manifest.json") {
                    out.raw_copy_file(entry).unwrap();
                }
            }
            out.start_file("manifest.json", SimpleFileOptions::default()).unwrap();
            let m = Manifest { format: "cellx".into(), format_version: FORMAT_VERSION + 1, app_version: "9".into() };
            out.write_all(&serde_json::to_vec(&m).unwrap()).unwrap();
            out.finish().unwrap();
        }
        let e = open_project(&newer).err().unwrap().to_string();
        assert!(e.contains("지원하지 않는 프로젝트 형식"), "{e}");
    }

    #[test]
    fn what_an_older_version_would_drop_needs_format_version_4() {
        use crate::extras::{Aggregate, PivotDef, PivotSource, PivotSubtotal, ShowAs};
        let version = |edit: &dyn Fn(&mut PivotDef)| {
            let mut wb = Workbook::new().unwrap();
            for (r, row) in [["지역", "월", "매출"], ["서울", "1월", "10"], ["부산", "2월", "20"]].iter().enumerate() {
                for (c, v) in row.iter().enumerate() {
                    wb.set_input(0, r as i32 + 1, c as i32 + 1, v).unwrap();
                }
            }
            let source = PivotSource::Range { range: "A1:C3".into() };
            let mut p = PivotDef { source, ..crate::objects::tests::model_pivot(&["지역", "월"], None, &[("매출", Aggregate::Sum)], 10) };
            edit(&mut p);
            wb.save_pivot(p, false).unwrap();
            format_version_for(&wb)
        };
        assert_eq!(version(&|_| ()), 1);
        assert_eq!(version(&|p| p.values[0].show_as = Some(ShowAs::PercentOfParentRow)), 4);
        assert_eq!(version(&|p| p.subtotals = vec![PivotSubtotal { field: "지역".into(), top: false }]), 4);

        let mut wb = Workbook::new().unwrap();
        assert_eq!(format_version_for(&wb), 1);
        wb.add_watches(0, crate::workbook::CellRange { r0: 1, c0: 1, r1: 1, c1: 1 }).unwrap();
        assert_eq!(format_version_for(&wb), 4);
    }

    #[test]
    fn project_without_model_json_opens() {
        let mut wb = Workbook::new().unwrap();
        let dir = new_work_dir().unwrap();
        let path = dir.join("old.cellx");
        save_project(&mut wb, &path).unwrap();
        // Copy the archive without model.json.
        let old = dir.join("older.cellx");
        {
            let mut src = zip::ZipArchive::new(File::open(&path).unwrap()).unwrap();
            let mut out = zip::ZipWriter::new(File::create(&old).unwrap());
            for i in 0..src.len() {
                let entry = src.by_index_raw(i).unwrap();
                if entry.name().is_ok_and(|n| n != "model.json") {
                    out.raw_copy_file(entry).unwrap();
                }
            }
            out.finish().unwrap();
        }
        let reopened = open_project(&old).unwrap();
        assert!(reopened.data_model().is_empty());
        // Nor reports.json (older than automatic reports).
        let (_, assets) = open_project_assets(&old).unwrap();
        assert!(assets.reports.is_empty());
    }

    #[test]
    fn reports_round_trip_with_the_other_assets() {
        let mut wb = Workbook::new().unwrap();
        let dir = new_work_dir().unwrap();
        let path = dir.join("reports.cellx");
        let report: ReportSpec = serde_json::from_str(
            r#"{"id":"daily","name":"매일","outputs":[{"kind":"workbook","path":"out/{date}.xlsx"}]}"#,
        )
        .unwrap();
        let assets = ProjectAssets { reports: vec![report], ..ProjectAssets::default() };
        save_project_assets(&mut wb, &path, &assets).unwrap();
        let (_, back) = open_project_assets(&path).unwrap();
        assert_eq!(back, assets);
        assert_eq!(read_reports(&path).unwrap(), assets.reports);
        // The older entry points still open it (and drop the reports when they save).
        let (mut wb, ..) = open_project_with_execution_history(&path).unwrap();
        save_project(&mut wb, &path).unwrap();
        assert!(open_project_assets(&path).unwrap().1.reports.is_empty());
    }

    #[test]
    fn power_queries_round_trip() {
        use crate::powerquery::{Mashup, QuerySettings};
        let section = "section Section1;\r\nshared 매출 = let\r\n    원본 = Excel.CurrentWorkbook(){[Name=\"표1\"]}[Content]\r\nin\r\n    원본;\r\nshared 연결 = 매출;";
        let mut settings = std::collections::HashMap::new();
        settings.insert(
            "매출".to_string(),
            QuerySettings { load_to_sheet: true, target_table: Some("매출".into()), load_to_data_model: false },
        );
        let mashup = Mashup {
            part: "customXml/item1.xml".into(),
            section: section.into(),
            queries: crate::powerquery::m::parse_section(section).unwrap(),
            settings,
        };
        let mut wb = Workbook::new().unwrap();
        let dir = new_work_dir().unwrap();
        let path = dir.join("pq.cellx");
        let assets = ProjectAssets { power_query: Some(mashup.clone()), ..ProjectAssets::default() };
        save_project_assets(&mut wb, &path, &assets).unwrap();
        let (mut wb, back) = open_project_assets(&path).unwrap();
        assert_eq!(back.power_query.as_ref(), Some(&mashup));
        assert_eq!(back.power_query.unwrap().queries.len(), 2);
        // Without queries nothing is written, and a broken entry only means none.
        save_project_assets(&mut wb, &path, &ProjectAssets::default()).unwrap();
        let mut zip = zip::ZipArchive::new(File::open(&path).unwrap()).unwrap();
        assert!(zip.by_name("power_query.json").is_err());
        drop(zip);
        let broken = dir.join("broken.cellx");
        {
            let mut src = zip::ZipArchive::new(File::open(&path).unwrap()).unwrap();
            let mut out = zip::ZipWriter::new(File::create(&broken).unwrap());
            for i in 0..src.len() {
                out.raw_copy_file(src.by_index_raw(i).unwrap()).unwrap();
            }
            out.start_file("power_query.json", SimpleFileOptions::default()).unwrap();
            out.write_all(br#"{"section":"section Section1; shared A = let in"}"#).unwrap();
            out.finish().unwrap();
        }
        assert!(open_project_assets(&broken).unwrap().1.power_query.is_none());
    }

    /// A large project opens without the data file passing through memory.
    /// `CELLX_BIG_PROJECT=path.cellx cargo test --release -- --ignored open_big_project`
    #[test]
    #[ignore]
    fn open_big_project() {
        let Ok(path) = std::env::var("CELLX_BIG_PROJECT") else { return };
        let t = std::time::Instant::now();
        let mut wb = open_project(Path::new(&path)).unwrap();
        eprintln!("열기 {:?}, 표 {:?}", t.elapsed(), wb.tables().unwrap().iter().map(|t| (t.name.clone(), t.rows)).collect::<Vec<_>>());
    }
}
