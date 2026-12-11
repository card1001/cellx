//! Report definitions: what an automatic report run does with a project.
//!
//! A project keeps its reports in `reports.json`. A report says which saved
//! connections to refresh, which cleaning pipelines to run (and into which
//! data sheets), how to treat quality rules, and which files to write. The
//! runner (`cellx-run`) carries a report out; this module only holds the
//! definition and checks it: nothing here touches the network or writes files.
//!
//! See `docs/design/auto-report.md` (sections 4 and 6.1).

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::data::{is_valid_table_name, TextEncoding};
use crate::project::{SavedConnector, SavedPipeline};
use crate::workbook::Workbook;

fn yes() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ReportSpec {
    /// Unique within the project; names the run history file.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub refresh: RefreshPlan,
    #[serde(default)]
    pub on_refresh_error: OnError,
    /// Run in dependency order, not in the order written.
    #[serde(default)]
    pub pipelines: Vec<PipelineRun>,
    #[serde(default)]
    pub quality: QualityPolicy,
    #[serde(default = "yes")]
    pub refresh_pivots: bool,
    #[serde(default)]
    pub outputs: Vec<ReportOutput>,
    #[serde(default = "yes")]
    pub save_project: bool,
    #[serde(default)]
    pub schedule: Option<Schedule>,
    #[serde(default)]
    pub notify: Notify,
}

/// Which saved connections a run refreshes.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum RefreshPlan {
    /// Every saved connection, in the project's order.
    #[default]
    All,
    None,
    /// These connections (ids), in the project's order.
    Only {
        connectors: Vec<String>,
    },
}

/// What a failed refresh does to the run.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum OnError {
    /// Stop: no report from stale data.
    #[default]
    Fail,
    /// Go on with the data from before; the run ends as a warning.
    Continue,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PipelineRun {
    pub pipeline_id: String,
    pub output_table: String,
    /// Add only the source's new rows when the saved checkpoint allows it;
    /// otherwise the output is built again (the app's rules).
    #[serde(default)]
    pub incremental: bool,
}

/// What rows that break a data sheet's quality rules do to the run.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum QualityPolicy {
    Ignore,
    /// Count them; the run ends as a warning.
    #[default]
    Warn,
    Fail,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReportOutput {
    /// The sheets as xlsx, as 'Save as xlsx' writes them. `sheets`: only these
    /// (see `sheet_pick`).
    Workbook {
        path: String,
        #[serde(default)]
        sheets: Option<Vec<String>>,
        #[serde(default)]
        overwrite: Overwrite,
    },
    /// A whole data sheet (no filter, in row order).
    DataSheet {
        table: String,
        path: String,
        format: DataFormat,
        #[serde(default)]
        encoding: Option<String>,
        #[serde(default)]
        overwrite: Overwrite,
    },
    /// One sheet as displayed values (Excel's 'CSV UTF-8').
    SheetCsv {
        sheet: String,
        path: String,
        #[serde(default)]
        encoding: Option<String>,
        #[serde(default)]
        overwrite: Overwrite,
    },
}

impl ReportOutput {
    pub fn path(&self) -> &str {
        match self {
            ReportOutput::Workbook { path, .. }
            | ReportOutput::DataSheet { path, .. }
            | ReportOutput::SheetCsv { path, .. } => path,
        }
    }

    pub fn overwrite(&self) -> Overwrite {
        match self {
            ReportOutput::Workbook { overwrite, .. }
            | ReportOutput::DataSheet { overwrite, .. }
            | ReportOutput::SheetCsv { overwrite, .. } => *overwrite,
        }
    }

    /// The file extension the output's format needs.
    pub fn extension(&self) -> &'static str {
        match self {
            ReportOutput::Workbook { .. } => "xlsx",
            ReportOutput::DataSheet { format, .. } => format.extension(),
            ReportOutput::SheetCsv { .. } => "csv",
        }
    }

    /// What is written, for the run history: a sheet or data sheet name.
    pub fn target(&self) -> String {
        match self {
            ReportOutput::Workbook { .. } => "workbook".into(),
            ReportOutput::DataSheet { table, .. } => table.clone(),
            ReportOutput::SheetCsv { sheet, .. } => sheet.clone(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DataFormat {
    Csv,
    Xlsx,
    Parquet,
}

impl DataFormat {
    pub fn extension(self) -> &'static str {
        match self {
            DataFormat::Csv => "csv",
            DataFormat::Xlsx => "xlsx",
            DataFormat::Parquet => "parquet",
        }
    }
}

/// What happens when an output's file already exists.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Overwrite {
    /// Replace it.
    #[default]
    Replace,
    /// Fail that output (for paths with a date in them).
    Keep,
    /// Write `name (2).ext`, `name (3).ext`, ...
    Number,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Schedule {
    pub repeat: Repeat,
    /// "HH:MM", the computer's local time, 1 to 24 of them.
    pub times: Vec<String>,
    #[serde(default)]
    pub catch_up: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Repeat {
    Daily,
    Weekly { days: Vec<Weekday> },
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Weekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Weekday {
    /// Monday is 0.
    pub fn from_index(index: u32) -> Weekday {
        [
            Weekday::Mon,
            Weekday::Tue,
            Weekday::Wed,
            Weekday::Thu,
            Weekday::Fri,
            Weekday::Sat,
            Weekday::Sun,
        ][(index % 7) as usize]
    }

    pub fn short(self) -> &'static str {
        match self {
            Weekday::Mon => "mon",
            Weekday::Tue => "tue",
            Weekday::Wed => "wed",
            Weekday::Thu => "thu",
            Weekday::Fri => "fri",
            Weekday::Sat => "sat",
            Weekday::Sun => "sun",
        }
    }
}

/// Failure notices. The webhook address itself is in the OS credential
/// store under `credential_ref`, never in the project.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Notify {
    #[serde(default)]
    pub webhook: Option<Webhook>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Webhook {
    pub kind: WebhookKind,
    pub credential_ref: String,
    #[serde(default)]
    pub when: NotifyWhen,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WebhookKind {
    Slack,
    Teams,
    Json,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum NotifyWhen {
    #[default]
    Failure,
    Always,
}

/// The moment a run started, in local time: every output of one run uses
/// the same values for `{date}`, `{time}` and the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathStamp {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub weekday: Weekday,
}

/// Something wrong with a report definition. A report with problems is kept
/// but not run (exit code 2).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SpecProblem {
    /// Where: `outputs[1].path`, `pipelines[0]`, `schedule.times`, ...
    pub field: String,
    pub message: String,
}

fn problem(field: impl Into<String>, message: impl Into<String>) -> SpecProblem {
    SpecProblem {
        field: field.into(),
        message: message.into(),
    }
}

/// Characters that cannot be in a file name on one of the systems.
fn file_name_safe(text: &str) -> String {
    text.chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect()
}

/// Fills a path template: `{date}` (2026-12-07), `{time}` (0700), `{yyyy}`,
/// `{mm}`, `{dd}`, `{weekday}` (mon...), `{report}`, `{project}`. A relative
/// result is taken from `base` (the project's folder). An unknown `{...}`,
/// or a `{` without its `}`, is an error.
pub fn expand_path(
    template: &str,
    stamp: &PathStamp,
    report: &str,
    project: &str,
    base: &Path,
) -> Result<PathBuf, String> {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let close = after
            .find('}')
            .ok_or_else(|| format!("경로 틀의 '{{'가 닫히지 않았습니다: {template}"))?;
        let key = &after[..close];
        let value = match key {
            "date" => format!("{:04}-{:02}-{:02}", stamp.year, stamp.month, stamp.day),
            "time" => format!("{:02}{:02}", stamp.hour, stamp.minute),
            "yyyy" => format!("{:04}", stamp.year),
            "mm" => format!("{:02}", stamp.month),
            "dd" => format!("{:02}", stamp.day),
            "weekday" => stamp.weekday.short().to_string(),
            "report" => file_name_safe(report),
            "project" => file_name_safe(project),
            other => return Err(format!("경로 틀에 알 수 없는 항목이 있습니다: {{{other}}}")),
        };
        out.push_str(&value);
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    if out.trim().is_empty() {
        return Err("출력 경로가 비어 있습니다".into());
    }
    let path = PathBuf::from(out);
    Ok(if path.is_absolute() {
        path
    } else {
        base.join(path)
    })
}

/// For comparing paths: the same file whether written `a/../b` or `B` (on a
/// case-insensitive disk, which Windows and macOS have by default).
fn path_key(path: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    for c in path.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                parts.pop();
            }
            other => parts.push(other.as_os_str().to_string_lossy().to_lowercase()),
        }
    }
    parts.join("/")
}

fn valid_time(text: &str) -> bool {
    let b = text.as_bytes();
    if b.len() != 5
        || b[2] != b':'
        || !b
            .iter()
            .enumerate()
            .all(|(i, c)| i == 2 || c.is_ascii_digit())
    {
        return false;
    }
    let h = (b[0] - b'0') * 10 + (b[1] - b'0');
    let m = (b[3] - b'0') * 10 + (b[4] - b'0');
    h < 24 && m < 60
}

fn valid_encoding(name: &str, csv: bool) -> bool {
    let n = name.trim().to_ascii_lowercase();
    if n.is_empty() || n == "auto" || n == "utf-8" || n == "utf8" {
        return true;
    }
    if csv && (n == "utf-8-nobom" || n == "utf8-nobom") {
        return true;
    }
    matches!(TextEncoding::from_name(&n), Some(TextEncoding::Legacy(_)))
}

/// A sample moment for checking templates and comparing output paths.
const SAMPLE_STAMP: PathStamp = PathStamp {
    year: 2026,
    month: 1,
    day: 2,
    hour: 7,
    minute: 0,
    weekday: Weekday::Fri,
};

impl ReportSpec {
    /// Indexes into `pipelines`, each after the pipelines whose results it
    /// reads (as its source or a join or union input); otherwise in the order
    /// written. Fails when two pipelines read each other's results.
    pub fn pipeline_order(&self, saved: &[SavedPipeline]) -> Result<Vec<usize>, String> {
        let inputs: Vec<Vec<String>> = self
            .pipelines
            .iter()
            .map(|run| {
                saved
                    .iter()
                    .find(|p| p.id == run.pipeline_id)
                    .map(|p| {
                        let mut t = p.pipeline.required_join_tables();
                        t.push(p.pipeline.source_table.clone());
                        t.into_iter().map(|t| t.to_lowercase()).collect()
                    })
                    .unwrap_or_default()
            })
            .collect();
        let outputs: Vec<String> = self
            .pipelines
            .iter()
            .map(|r| r.output_table.to_lowercase())
            .collect();
        let n = self.pipelines.len();
        // deps[i]: the runs whose output run i reads.
        let deps: Vec<Vec<usize>> = (0..n)
            .map(|i| {
                (0..n)
                    .filter(|&j| j != i && inputs[i].contains(&outputs[j]))
                    .collect()
            })
            .collect();
        let mut done = vec![false; n];
        let mut order = Vec::with_capacity(n);
        while order.len() < n {
            let next = (0..n).find(|&i| !done[i] && deps[i].iter().all(|&d| done[d]));
            match next {
                Some(i) => {
                    done[i] = true;
                    order.push(i);
                }
                None => {
                    let stuck: Vec<&str> = (0..n)
                        .filter(|&i| !done[i])
                        .map(|i| self.pipelines[i].pipeline_id.as_str())
                        .collect();
                    return Err(format!(
                        "정리 파이프라인이 서로의 결과를 원본으로 씁니다: {}",
                        stuck.join(", ")
                    ));
                }
            }
        }
        Ok(order)
    }

    /// The connections a run refreshes, as indexes into `connectors`.
    pub fn connectors_to_refresh(&self, connectors: &[SavedConnector]) -> Vec<usize> {
        match &self.refresh {
            RefreshPlan::All => (0..connectors.len()).collect(),
            RefreshPlan::None => Vec::new(),
            RefreshPlan::Only { connectors: ids } => (0..connectors.len())
                .filter(|&i| ids.iter().any(|id| *id == connectors[i].id))
                .collect(),
        }
    }

    /// SHA-256 of the definition as JSON with sorted keys: a schedule turned
    /// on for one definition is not run for a changed one.
    pub fn spec_hash(&self) -> String {
        let value = serde_json::to_value(self).unwrap_or(serde_json::Value::Null);
        let mut text = String::new();
        canonical_json(&value, &mut text);
        let digest = Sha256::digest(text.as_bytes());
        digest.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Everything that keeps the report from running. `project` is the
    /// project file (outputs may not overwrite it), when it has one.
    pub fn validate(
        &self,
        wb: &mut Workbook,
        pipelines: &[SavedPipeline],
        connectors: &[SavedConnector],
        project: Option<&Path>,
    ) -> Vec<SpecProblem> {
        let mut out = Vec::new();
        if self.id.is_empty()
            || self.id.len() > 64
            || !self
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            out.push(problem(
                "id",
                "보고서 id는 1~64자의 영문·숫자·'-'·'_'만 쓸 수 있습니다",
            ));
        }
        if self.name.trim().is_empty() {
            out.push(problem("name", "보고서 이름이 비어 있습니다"));
        }

        // Data sheets that exist once the refresh and pipelines are done.
        let mut tables: HashSet<String> = wb
            .data()
            .table_names()
            .unwrap_or_default()
            .into_iter()
            .map(|t| t.to_lowercase())
            .collect();
        if let RefreshPlan::Only { connectors: ids } = &self.refresh {
            for (i, id) in ids.iter().enumerate() {
                if !connectors.iter().any(|c| c.id == *id) {
                    out.push(problem(
                        format!("refresh.connectors[{i}]"),
                        format!("저장된 연결이 없습니다: {id}"),
                    ));
                }
            }
        }
        for i in self.connectors_to_refresh(connectors) {
            tables.insert(connectors[i].table_name.to_lowercase());
        }

        let mut seen_outputs = HashSet::new();
        for (i, run) in self.pipelines.iter().enumerate() {
            let field = format!("pipelines[{i}]");
            if !is_valid_table_name(&run.output_table) {
                out.push(problem(
                    &field,
                    format!("결과 표 이름을 쓸 수 없습니다: {}", run.output_table),
                ));
            }
            if !seen_outputs.insert(run.output_table.to_lowercase()) {
                out.push(problem(
                    &field,
                    format!(
                        "두 정리 파이프라인이 같은 결과 표에 씁니다: {}",
                        run.output_table
                    ),
                ));
            }
            match pipelines.iter().find(|p| p.id == run.pipeline_id) {
                None => out.push(problem(
                    &field,
                    format!("저장된 정리 파이프라인이 없습니다: {}", run.pipeline_id),
                )),
                Some(p) => {
                    let mut inputs = p.pipeline.required_join_tables();
                    inputs.push(p.pipeline.source_table.clone());
                    if inputs
                        .iter()
                        .any(|t| t.eq_ignore_ascii_case(&run.output_table))
                    {
                        out.push(problem(
                            &field,
                            "결과 표가 그 파이프라인의 원본(또는 조인·UNION 입력)과 같습니다",
                        ));
                    }
                }
            }
            tables.insert(run.output_table.to_lowercase());
        }
        for (i, run) in self.pipelines.iter().enumerate() {
            if let Some(p) = pipelines.iter().find(|p| p.id == run.pipeline_id) {
                let mut inputs = p.pipeline.required_join_tables();
                inputs.push(p.pipeline.source_table.clone());
                for t in inputs {
                    if !tables.contains(&t.to_lowercase()) {
                        out.push(problem(
                            format!("pipelines[{i}]"),
                            format!("원본 데이터 시트가 없습니다: {t}"),
                        ));
                    }
                }
            }
        }
        if let Err(e) = self.pipeline_order(pipelines) {
            out.push(problem("pipelines", e));
        }

        if self.outputs.is_empty() && !self.save_project {
            out.push(problem(
                "outputs",
                "출력도 프로젝트 저장도 없어 실행할 일이 없습니다",
            ));
        }
        let sheets = wb.sheet_names();
        let project_name = project
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let base = project
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let mut forbidden: Vec<(String, String)> = Vec::new();
        if let Some(p) = project {
            forbidden.push((path_key(p), "프로젝트 파일 자신에는 쓸 수 없습니다".into()));
        }
        for c in connectors.iter().filter(|c| c.source_type == "local_file") {
            forbidden.push((
                path_key(Path::new(&c.path)),
                format!("연결 '{}'의 원본 파일에는 쓸 수 없습니다", c.name),
            ));
        }
        let mut seen_paths: Vec<String> = Vec::new();
        for (i, output) in self.outputs.iter().enumerate() {
            let field = format!("outputs[{i}]");
            match output {
                ReportOutput::Workbook { sheets: picked, .. } => {
                    if let Some(picked) = picked {
                        if picked.is_empty() {
                            out.push(problem(&field, "내보낼 시트를 하나 이상 고르세요"));
                        }
                        for sheet in picked {
                            if !sheets
                                .iter()
                                .any(|s| s.to_lowercase() == sheet.to_lowercase())
                            {
                                out.push(problem(&field, format!("시트가 없습니다: {sheet}")));
                            }
                        }
                    }
                }
                ReportOutput::DataSheet {
                    table,
                    format,
                    encoding,
                    ..
                } => {
                    if !tables.contains(&table.to_lowercase()) {
                        out.push(problem(&field, format!("데이터 시트가 없습니다: {table}")));
                    }
                    if let Some(e) = encoding {
                        if *format != DataFormat::Csv || !valid_encoding(e, false) {
                            out.push(problem(
                                &field,
                                format!("이 형식에 쓸 수 없는 인코딩입니다: {e}"),
                            ));
                        }
                    }
                }
                ReportOutput::SheetCsv {
                    sheet, encoding, ..
                } => {
                    if !sheets
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(sheet) || s == sheet)
                    {
                        out.push(problem(&field, format!("시트가 없습니다: {sheet}")));
                    }
                    if let Some(e) = encoding {
                        if !valid_encoding(e, true) {
                            out.push(problem(&field, format!("쓸 수 없는 인코딩입니다: {e}")));
                        }
                    }
                }
            }
            let path = match expand_path(
                output.path(),
                &SAMPLE_STAMP,
                &self.name,
                &project_name,
                &base,
            ) {
                Ok(p) => p,
                Err(e) => {
                    out.push(problem(format!("{field}.path"), e));
                    continue;
                }
            };
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if !ext.eq_ignore_ascii_case(output.extension()) {
                out.push(problem(
                    format!("{field}.path"),
                    format!("이 출력은 확장자가 .{}여야 합니다", output.extension()),
                ));
            }
            let key = path_key(&path);
            if let Some((_, why)) = forbidden.iter().find(|(k, _)| *k == key) {
                out.push(problem(format!("{field}.path"), why.clone()));
            }
            if seen_paths.contains(&key) {
                out.push(problem(
                    format!("{field}.path"),
                    "두 출력이 같은 파일에 씁니다",
                ));
            }
            seen_paths.push(key);
        }

        if let Some(schedule) = &self.schedule {
            if schedule.times.is_empty() || schedule.times.len() > 24 {
                out.push(problem("schedule.times", "예약 시각은 1~24개여야 합니다"));
            }
            for t in &schedule.times {
                if !valid_time(t) {
                    out.push(problem(
                        "schedule.times",
                        format!("시각은 HH:MM 형식이어야 합니다: {t}"),
                    ));
                }
            }
            if let Repeat::Weekly { days } = &schedule.repeat {
                if days.is_empty() {
                    out.push(problem(
                        "schedule.repeat",
                        "매주 예약에는 요일이 하나 이상 있어야 합니다",
                    ));
                }
            }
        }
        if let Some(w) = &self.notify.webhook {
            if w.credential_ref.trim().is_empty() {
                out.push(problem(
                    "notify.webhook",
                    "웹후크 주소의 자격 증명 키가 비어 있습니다",
                ));
            }
        }
        out
    }
}

/// Checks a project's reports together: ids must differ.
pub fn duplicate_ids(reports: &[ReportSpec]) -> Vec<String> {
    let mut seen = BTreeMap::new();
    for r in reports {
        *seen.entry(r.id.as_str()).or_insert(0) += 1;
    }
    seen.into_iter()
        .filter(|(_, n)| *n > 1)
        .map(|(id, _)| id.to_string())
        .collect()
}

fn canonical_json(value: &serde_json::Value, out: &mut String) {
    match value {
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::Value::String((*k).clone()).to_string());
                out.push(':');
                canonical_json(&map[*k], out);
            }
            out.push('}');
        }
        serde_json::Value::Array(items) => {
            out.push('[');
            for (i, v) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical_json(v, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transform::TransformPipeline;

    fn spec(json: &str) -> ReportSpec {
        serde_json::from_str(json).unwrap()
    }

    fn saved(id: &str, source: &str) -> SavedPipeline {
        SavedPipeline {
            id: id.into(),
            name: id.into(),
            pipeline: TransformPipeline {
                source_table: source.into(),
                steps: Vec::new(),
            },
            last_incremental_source_rid: None,
            incremental_output_table: None,
            incremental_source_signature: None,
            power_query: None,
        }
    }

    #[test]
    fn defaults_fill_a_short_definition() {
        let s = spec(
            r#"{"id":"daily","name":"매일","outputs":[{"kind":"workbook","path":"out.xlsx"}]}"#,
        );
        assert_eq!(s.refresh, RefreshPlan::All);
        assert_eq!(s.on_refresh_error, OnError::Fail);
        assert_eq!(s.quality, QualityPolicy::Warn);
        assert!(s.refresh_pivots && s.save_project);
        assert_eq!(s.outputs[0].overwrite(), Overwrite::Replace);
        let back: ReportSpec = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
        let only = spec(
            r#"{"id":"a","name":"a","refresh":{"mode":"only","connectors":["c1"]},
            "schedule":{"repeat":{"kind":"weekly","days":["mon","fri"]},"times":["07:00"]}}"#,
        );
        assert_eq!(
            only.refresh,
            RefreshPlan::Only {
                connectors: vec!["c1".into()]
            }
        );
        assert!(
            matches!(&only.schedule.as_ref().unwrap().repeat, Repeat::Weekly { days } if days == &[Weekday::Mon, Weekday::Fri])
        );
    }

    #[test]
    fn path_templates() {
        let stamp = PathStamp {
            year: 2026,
            month: 12,
            day: 7,
            hour: 7,
            minute: 5,
            weekday: Weekday::Mon,
        };
        let base = Path::new("/data/reports");
        assert_eq!(
            expand_path("out/매출_{date}_{time}.xlsx", &stamp, "r", "p", base).unwrap(),
            PathBuf::from("/data/reports/out/매출_2026-12-07_0705.xlsx")
        );
        assert_eq!(
            expand_path(
                "/tmp/{yyyy}/{mm}/{dd}-{weekday}-{report}-{project}.csv",
                &stamp,
                "a/b:c",
                "매출",
                base
            )
            .unwrap(),
            PathBuf::from("/tmp/2026/12/07-mon-a_b_c-매출.csv")
        );
        assert!(expand_path("{month}.csv", &stamp, "r", "p", base)
            .unwrap_err()
            .contains("{month}"));
        assert!(expand_path("{date.csv", &stamp, "r", "p", base).is_err());
        assert!(expand_path("  ", &stamp, "r", "p", base).is_err());
    }

    #[test]
    fn pipelines_run_after_the_pipelines_they_read() {
        let s = spec(
            r#"{"id":"a","name":"a","pipelines":[
            {"pipeline_id":"summary","output_table":"orders_sum"},
            {"pipeline_id":"clean","output_table":"orders_clean"},
            {"pipeline_id":"other","output_table":"misc"}]}"#,
        );
        let list = [
            saved("summary", "orders_clean"),
            saved("clean", "orders"),
            saved("other", "misc_src"),
        ];
        assert_eq!(s.pipeline_order(&list).unwrap(), vec![1, 0, 2]);

        let cyc = spec(
            r#"{"id":"a","name":"a","pipelines":[
            {"pipeline_id":"x","output_table":"tx"},{"pipeline_id":"y","output_table":"ty"}]}"#,
        );
        let e = cyc
            .pipeline_order(&[saved("x", "ty"), saved("y", "tx")])
            .unwrap_err();
        assert!(e.contains("x, y"), "{e}");
    }

    #[test]
    fn sql_steps_order_pipelines_by_the_sheets_they_read() {
        use crate::transform::TransformStep;
        // `report` reads `orders_clean` only inside its SQL step, so it runs
        // after `clean`, which writes that sheet, though written first.
        let s = spec(
            r#"{"id":"a","name":"a","pipelines":[
            {"pipeline_id":"report","output_table":"report_out"},
            {"pipeline_id":"clean","output_table":"orders_clean"}]}"#,
        );
        let mut report = saved("report", "customers");
        report.pipeline.steps.push(TransformStep::Sql {
            sql: "SELECT c.*, o.total FROM input c JOIN orders_clean o USING (id)".into(),
            tables: vec!["Orders_Clean".into()],
        });
        let list = [report.clone(), saved("clean", "orders")];
        assert_eq!(s.pipeline_order(&list).unwrap(), vec![1, 0]);
        // Without the clean pipeline the SQL step's sheet must already exist.
        let alone = spec(
            r#"{"id":"a","name":"a","pipelines":[{"pipeline_id":"report","output_table":"report_out"}]}"#,
        );
        let mut wb = Workbook::new().unwrap();
        wb.data()
            .create_table_from_sql("customers", "SELECT 1 AS id")
            .unwrap();
        let problems = alone.validate(&mut wb, &[report.clone()], &[], None);
        assert!(
            problems.iter().any(|p| p.message.contains("Orders_Clean")),
            "{problems:?}"
        );
        // A SQL step may not write the sheet it reads.
        let onto = spec(
            r#"{"id":"a","name":"a","pipelines":[{"pipeline_id":"report","output_table":"orders_clean"}]}"#,
        );
        let problems = onto.validate(&mut wb, &[report], &[], None);
        assert!(
            problems.iter().any(|p| p.message.contains("결과 표가")),
            "{problems:?}"
        );
    }

    #[test]
    fn hash_ignores_key_order_but_not_content() {
        let a = spec(r#"{"id":"a","name":"n","outputs":[{"kind":"workbook","path":"o.xlsx"}]}"#);
        let b = spec(r#"{"name":"n","outputs":[{"path":"o.xlsx","kind":"workbook"}],"id":"a"}"#);
        assert_eq!(a.spec_hash(), b.spec_hash());
        assert_eq!(a.spec_hash().len(), 64);
        let c = spec(r#"{"id":"a","name":"n","outputs":[{"kind":"workbook","path":"p.xlsx"}]}"#);
        assert_ne!(a.spec_hash(), c.spec_hash());
    }

    #[test]
    fn validation_finds_each_problem() {
        let mut wb = Workbook::new().unwrap();
        wb.data()
            .create_table_from_sql("orders", "SELECT 1 AS id")
            .unwrap();
        let pipelines = [saved("clean", "orders"), saved("loop", "orders_clean")];
        let connectors = [SavedConnector {
            id: "c1".into(),
            name: "원본".into(),
            path: "/data/src.csv".into(),
            table_name: "src".into(),
            locale: "ko".into(),
            schema: Vec::new(),
            fingerprint: String::new(),
            sheet: None,
            header: true,
            source_type: "local_file".into(),
            query: None,
            credential_ref: None,
            refresh_minutes: None,
            incremental_key: None,
        }];
        let project = Path::new("/data/매출.cellx");
        let sheet = wb.sheet_names()[0].clone();
        let good = spec(&format!(
            r#"{{"id":"daily-1","name":"매일","pipelines":[{{"pipeline_id":"clean","output_table":"orders_clean"}}],
            "outputs":[{{"kind":"workbook","path":"out/{{date}}.xlsx"}},
                       {{"kind":"data_sheet","table":"orders_clean","path":"out/c.csv","format":"csv","encoding":"cp949"}},
                       {{"kind":"data_sheet","table":"src","path":"/elsewhere/s.parquet","format":"parquet"}},
                       {{"kind":"sheet_csv","sheet":"{sheet}","path":"out/s.csv"}}],
            "schedule":{{"repeat":{{"kind":"daily"}},"times":["07:00","23:59"]}}}}"#
        ));
        assert_eq!(
            good.validate(&mut wb, &pipelines, &connectors, Some(project)),
            vec![]
        );

        let bad = spec(
            r#"{"id":"bad id","name":" ","refresh":{"mode":"only","connectors":["nope"]},
            "pipelines":[{"pipeline_id":"clean","output_table":"orders"},
                         {"pipeline_id":"missing","output_table":"x"},
                         {"pipeline_id":"loop","output_table":"x"}],
            "outputs":[{"kind":"workbook","path":"매출.cellx"},
                       {"kind":"workbook","path":"{when}.xlsx"},
                       {"kind":"data_sheet","table":"nope","path":"a.xlsx","format":"csv"},
                       {"kind":"sheet_csv","sheet":"없는 시트","path":"/data/src.csv"},
                       {"kind":"workbook","path":"./A.xlsx","sheets":["x"]},
                       {"kind":"data_sheet","table":"orders","path":"q.parquet","format":"parquet","encoding":"cp949"}],
            "schedule":{"repeat":{"kind":"weekly","days":[]},"times":["7:00","24:00"]}}"#,
        );
        let problems = bad.validate(&mut wb, &pipelines, &connectors, Some(project));
        let text: Vec<String> = problems
            .iter()
            .map(|p| format!("{}: {}", p.field, p.message))
            .collect();
        let has = |field: &str, part: &str| {
            text.iter()
                .any(|t| t.starts_with(&format!("{field}: ")) && t.contains(part))
        };
        assert!(has("id", "영문"), "{text:#?}");
        assert!(has("name", "비어"));
        assert!(has("refresh.connectors[0]", "nope"));
        assert!(has("pipelines[0]", "원본"));
        assert!(has("pipelines[1]", "missing"));
        assert!(has("pipelines[2]", "같은 결과 표"));
        assert!(has(
            "pipelines[2]",
            "원본 데이터 시트가 없습니다: orders_clean"
        ));
        assert!(has("outputs[0].path", ".xlsx"));
        assert!(has("outputs[0].path", "프로젝트 파일"));
        assert!(has("outputs[1].path", "{when}"));
        assert!(has("outputs[2]", "nope"));
        assert!(has("outputs[2].path", ".csv"));
        assert!(has("outputs[3]", "없는 시트"));
        assert!(has("outputs[3].path", "원본 파일"));
        assert!(has("outputs[4]", "시트가 없습니다: x"));
        assert!(
            has("outputs[4].path", "같은 파일"),
            "a.xlsx and ./A.xlsx are one file"
        );
        assert!(has("outputs[5]", "인코딩"));
        assert!(has("schedule.times", "7:00") && has("schedule.times", "24:00"));
        assert!(has("schedule.repeat", "요일"));
    }

    #[test]
    fn duplicate_report_ids() {
        let a = spec(r#"{"id":"a","name":"1"}"#);
        let b = spec(r#"{"id":"b","name":"2"}"#);
        assert!(duplicate_ids(&[a.clone(), b.clone()]).is_empty());
        assert_eq!(duplicate_ids(&[a.clone(), b, a]), vec!["a".to_string()]);
    }
}
