//! Applying imported Power Query queries to a workbook (design 5절 '적용').
//!
//! Queries are applied in reference order (a query after the queries it
//! uses; a cycle is an error). For each query the source becomes a data sheet
//! (`<query>_src`: a table or named range of the open workbook, a CSV file or
//! a sheet of another xlsx file); the query is converted again with that
//! sheet's columns, and the converted recipe runs into the data sheet named
//! after the query (`data_sheet_name`). The recipe is returned as a
//! `SavedPipeline` for the project.
//!
//! A query that did not convert fully still gets its data sheet from the
//! converted steps, but queries that use it are not applied: their steps
//! would run on a result that differs from Power Query's.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use calamine::{Data, ExcelDateTime, ExcelDateTimeType, Range};
use ironcalc_base::cell::CellValue;
use ironcalc_base::Model;

use crate::data::CsvOptions;
use crate::error::{CellxError, Result};
use crate::project::{PowerQueryOrigin, SavedPipeline};
use crate::transform::{TransformPipeline, TransformStep};
use crate::workbook::Workbook;

use super::convert::{convert_query, data_sheet_name, ConvertContext, ConvertedQuery, QuerySource};
use super::m::{Expr, SharedQuery};
use super::mashup::Mashup;

/// Settings for applying queries.
#[derive(Debug, Clone, Default)]
pub struct ApplyOptions {
    /// Where the file a query reads now is, by the path written in the M code
    /// (a path such as `C:\Users\…\sales.csv` usually does not exist here).
    /// Paths not listed are used as written.
    pub file_paths: HashMap<String, PathBuf>,
    /// For queries that read a database: the data sheet already filled from
    /// a CellX connection for it (`source_sheet_name`), or why that failed.
    /// By query name.
    pub database_sources: HashMap<String, std::result::Result<String, String>>,
    /// Locale for guessing a CSV file's encoding (`ko-KR` when empty).
    pub locale: String,
}

/// The outcome for one query.
#[derive(Debug, Clone, PartialEq)]
pub struct AppliedQuery {
    pub name: String,
    /// Applied only because a selected query uses it.
    pub dependency: bool,
    /// The query converted with the source's columns (without columns when
    /// the source could not be read).
    pub converted: ConvertedQuery,
    /// The data sheet holding the source rows, when one was made.
    pub source_sheet: Option<String>,
    /// The data sheet named after the query, when the recipe ran.
    pub sheet: Option<String>,
    pub rows: Option<u64>,
    /// The recipe, when the recipe ran.
    pub pipeline: Option<SavedPipeline>,
    /// Why the source could not be read or the recipe did not run.
    pub error: Option<String>,
}

impl AppliedQuery {
    /// Every step converted and ran: queries that use this one can rely on it.
    pub fn is_complete(&self) -> bool {
        self.error.is_none() && self.sheet.is_some() && self.converted.is_complete()
    }
}

/// The source data sheet of a query: `<data sheet>_src`, within 64 bytes.
pub fn source_sheet_name(query: &str) -> String {
    let mut base = data_sheet_name(query);
    while base.len() > 60 {
        base.pop();
    }
    format!("{base}_src")
}

/// The other queries a query refers to by name (sources, merges, appends).
pub fn query_dependencies(query: &SharedQuery, names: &[&str]) -> Vec<String> {
    let Ok(expr) = &query.expr else { return Vec::new() };
    let mut bound = HashSet::new();
    let mut used = Vec::new();
    collect_idents(expr, &mut bound, &mut used);
    let mut deps = Vec::new();
    for name in used {
        if name != query.name && names.contains(&name.as_str()) && !bound.contains(&name) && !deps.contains(&name) {
            deps.push(name);
        }
    }
    deps
}

fn collect_idents(expr: &Expr, bound: &mut HashSet<String>, out: &mut Vec<String>) {
    match expr {
        Expr::Ident(name) => out.push(name.clone()),
        Expr::Text(_) | Expr::Number(_) | Expr::Logical(_) | Expr::Null | Expr::Type(_) => {}
        Expr::List(items) => items.iter().for_each(|e| collect_idents(e, bound, out)),
        Expr::Record(fields) => fields.iter().for_each(|(_, e)| collect_idents(e, bound, out)),
        Expr::Call(callee, args) => {
            collect_idents(callee, bound, out);
            args.iter().for_each(|e| collect_idents(e, bound, out));
        }
        Expr::Field(base, _) => {
            if let Some(base) = base {
                collect_idents(base, bound, out);
            }
        }
        Expr::Item(base, key) => {
            collect_idents(base, bound, out);
            collect_idents(key, bound, out);
        }
        Expr::Each(body) | Expr::Not(body) | Expr::Negate(body) => collect_idents(body, bound, out),
        Expr::Function(params, body) => {
            bound.extend(params.iter().cloned());
            collect_idents(body, bound, out);
        }
        Expr::Binary(_, a, b) => {
            collect_idents(a, bound, out);
            collect_idents(b, bound, out);
        }
        Expr::If(c, a, b) => {
            collect_idents(c, bound, out);
            collect_idents(a, bound, out);
            collect_idents(b, bound, out);
        }
        Expr::Let(bindings, body) => {
            bound.extend(bindings.iter().map(|b| b.name.clone()));
            bindings.iter().for_each(|b| collect_idents(&b.expr, bound, out));
            collect_idents(body, bound, out);
        }
        Expr::Try(body, otherwise) => {
            collect_idents(body, bound, out);
            if let Some(otherwise) = otherwise {
                collect_idents(otherwise, bound, out);
            }
        }
    }
}

/// The selected queries and the queries they use, each after the queries it
/// uses. A query that refers to itself through others is an error naming the
/// cycle. Returns (query index, applied only as a dependency).
pub fn query_order(queries: &[SharedQuery], selected: &[String]) -> Result<Vec<(usize, bool)>> {
    let names: Vec<&str> = queries.iter().map(|q| q.name.as_str()).collect();
    let deps: Vec<Vec<usize>> = queries
        .iter()
        .map(|q| {
            query_dependencies(q, &names)
                .iter()
                .filter_map(|d| names.iter().position(|n| n == d))
                .collect()
        })
        .collect();
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        New,
        Visiting,
        Done,
    }
    fn visit(
        i: usize,
        deps: &[Vec<usize>],
        names: &[&str],
        marks: &mut [Mark],
        path: &mut Vec<usize>,
        order: &mut Vec<usize>,
    ) -> Result<()> {
        match marks[i] {
            Mark::Done => return Ok(()),
            Mark::Visiting => {
                let start = path.iter().position(|&p| p == i).unwrap_or(0);
                let mut cycle: Vec<&str> = path[start..].iter().map(|&p| names[p]).collect();
                cycle.push(names[i]);
                return Err(CellxError::Bridge(format!("쿼리가 서로 참조합니다(순환): {}", cycle.join(" → "))));
            }
            Mark::New => {}
        }
        marks[i] = Mark::Visiting;
        path.push(i);
        for &d in &deps[i] {
            visit(d, deps, names, marks, path, order)?;
        }
        path.pop();
        marks[i] = Mark::Done;
        order.push(i);
        Ok(())
    }
    let mut marks = vec![Mark::New; queries.len()];
    let mut order = Vec::new();
    let mut chosen = Vec::new();
    for name in selected {
        let i = names
            .iter()
            .position(|n| n == name)
            .ok_or_else(|| CellxError::Bridge(format!("쿼리가 없습니다: {name}")))?;
        chosen.push(i);
        visit(i, &deps, &names, &mut marks, &mut Vec::new(), &mut order)?;
    }
    Ok(order.into_iter().map(|i| (i, !chosen.contains(&i))).collect())
}

/// Windows code page in `Csv.Document`'s `Encoding` → CellX encoding name.
fn csv_encoding(code: Option<u32>) -> Option<&'static str> {
    Some(match code? {
        65001 => "utf-8",
        1200 | 1201 => "utf-16",
        949 | 51949 => "cp949",
        932 => "shift-jis",
        936 | 54936 => "gbk",
        950 => "big5",
        1252 | 28591 => "windows-1252",
        _ => return None,
    })
}

impl Workbook {
    /// Applies the `selected` queries of `mashup` (and the queries they use)
    /// in reference order. A cycle among them is an error and changes nothing;
    /// otherwise each query's outcome, including failures, is in the list.
    pub fn apply_power_queries(
        &mut self,
        mashup: &Mashup,
        selected: &[String],
        options: &ApplyOptions,
    ) -> Result<Vec<AppliedQuery>> {
        let order = query_order(&mashup.queries, selected)?;
        let names: Vec<&str> = mashup.queries.iter().map(|q| q.name.as_str()).collect();
        let mut results: Vec<AppliedQuery> = Vec::new();
        let mut schemas: HashMap<String, Vec<String>> = HashMap::new();
        for (index, dependency) in order {
            let query = &mashup.queries[index];
            let blocked = query_dependencies(query, &names).into_iter().find(|d| {
                !results.iter().any(|r| r.name == *d && r.is_complete())
            });
            let result = match blocked {
                Some(dep) => {
                    let converted = convert_query(query, &ConvertContext::default());
                    AppliedQuery {
                        name: query.name.clone(),
                        dependency,
                        converted,
                        source_sheet: None,
                        sheet: None,
                        rows: None,
                        pipeline: None,
                        error: Some(format!("참조하는 쿼리({dep})를 모두 가져오지 못해 적용하지 않았습니다")),
                    }
                }
                None => self.apply_power_query(query, dependency, &schemas, options),
            };
            if let (Some(sheet), true) = (&result.sheet, result.is_complete()) {
                if let Ok(info) = self.data.table_info(sheet) {
                    schemas.insert(sheet.clone(), info.columns.into_iter().map(|c| c.name).collect());
                }
            }
            results.push(result);
        }
        self.reclassify_bridges()?;
        self.recalc()?;
        Ok(results)
    }

    fn apply_power_query(
        &mut self,
        query: &SharedQuery,
        dependency: bool,
        schemas: &HashMap<String, Vec<String>>,
        options: &ApplyOptions,
    ) -> AppliedQuery {
        let first = convert_query(query, &ConvertContext { table_schemas: schemas.clone(), ..Default::default() });
        let mut result = AppliedQuery {
            name: query.name.clone(),
            dependency,
            converted: first.clone(),
            source_sheet: None,
            sheet: None,
            rows: None,
            pipeline: None,
            error: None,
        };
        if matches!(first.source, QuerySource::Unsupported { .. }) && first.stopped.is_some() {
            // The M code did not parse or has no usable result step.
            result.error = first.stopped.as_ref().map(|s| s.reason.clone());
            return result;
        }
        // (source table, columns of that table, renames to Power Query's names)
        let source = match self.power_query_source(query, &first.source, schemas, options) {
            Ok(source) => source,
            Err(error) => {
                result.error = Some(error);
                return result;
            }
        };
        let (table, actual, renames, made) = source;
        if made {
            result.source_sheet = Some(table.clone());
        }
        let columns: Vec<String> = actual
            .iter()
            .map(|c| renames.iter().find(|(from, _)| from == c).map_or(c.clone(), |(_, to)| to.clone()))
            .collect();
        let mut context =
            ConvertContext { source_columns: Some(columns), table_schemas: schemas.clone(), pivot_values: HashMap::new() };
        let renamed: Vec<TransformStep> = renames
            .iter()
            .map(|(from, to)| TransformStep::RenameColumn { from: from.clone(), to: to.clone() })
            .collect();
        let mut converted = convert_query(query, &context);
        // Pivots on `List.Distinct(t[열])`: compute each value list from the
        // steps before it, then convert again.
        while let Some(pending) = converted.pending_pivot.take() {
            if context.pivot_values.contains_key(&pending.step) {
                break;
            }
            let mut prefix = renamed.clone();
            prefix.extend(converted.transforms());
            let pipeline = TransformPipeline { source_table: table.clone(), steps: prefix };
            // One more than a pivot allows, so too many values is reported.
            match self.data.distinct_values(&pipeline, &pending.column, 1025) {
                Ok(values) => {
                    context.pivot_values.insert(pending.step, values);
                    converted = convert_query(query, &context);
                }
                Err(error) => {
                    if let Some(stopped) = converted.stopped.as_mut() {
                        stopped.reason = format!("피벗 값 목록을 데이터에서 계산하지 못했습니다: {error}");
                    }
                    break;
                }
            }
        }
        let mut steps = renamed;
        steps.extend(converted.transforms());
        let origin = PowerQueryOrigin {
            query: query.name.clone(),
            m_code: query.code.clone(),
            step_names: renames
                .iter()
                .map(|_| String::new())
                .chain(converted.steps.iter().flat_map(|s| s.transforms.iter().map(move |_| s.names.join(", "))))
                .collect(),
            stopped_at: converted.stopped.as_ref().map(|s| s.name.clone()),
        };
        result.converted = converted;
        let pipeline = TransformPipeline { source_table: table, steps };
        let output = data_sheet_name(&query.name);
        match self.data.execute_transform(&output, &pipeline) {
            Ok(info) => {
                result.rows = Some(info.rows);
                result.sheet = Some(output.clone());
                result.pipeline = Some(SavedPipeline {
                    id: format!("pq-{output}"),
                    name: query.name.clone(),
                    pipeline,
                    last_incremental_source_rid: None,
                    incremental_output_table: None,
                    incremental_source_signature: None,
                    power_query: Some(origin),
                });
            }
            Err(error) => result.error = Some(format!("변환한 단계를 실행하지 못했습니다: {error}")),
        }
        result
    }

    /// Makes the source data sheet. Returns the table the recipe reads, its
    /// columns, renames from those columns to the names Power Query gives,
    /// and whether a new sheet was made (false for another query's sheet).
    fn power_query_source(
        &mut self,
        query: &SharedQuery,
        source: &QuerySource,
        schemas: &HashMap<String, Vec<String>>,
        options: &ApplyOptions,
    ) -> std::result::Result<(String, Vec<String>, Vec<(String, String)>, bool), String> {
        let target = source_sheet_name(&query.name);
        let file = |path: &str| -> std::result::Result<PathBuf, String> {
            let found = options.file_paths.get(path).cloned().unwrap_or_else(|| PathBuf::from(path));
            if found.is_file() {
                Ok(found)
            } else {
                Err(format!("원본 파일을 찾을 수 없습니다: {path} (지금 있는 위치를 지정하세요)"))
            }
        };
        let locale = if options.locale.is_empty() { "ko-KR" } else { options.locale.as_str() };
        match source {
            QuerySource::Query { name } => {
                let table = data_sheet_name(name);
                let columns = schemas
                    .get(&table)
                    .cloned()
                    .ok_or_else(|| format!("참조하는 쿼리({name})의 데이터 시트가 없습니다"))?;
                return Ok((table, columns, Vec::new(), false));
            }
            QuerySource::WorkbookTable { name, promote_headers } => {
                // Copying it goes through a temporary CSV file.
                if self.password().is_some() {
                    return Err("암호로 보호한 통합 문서의 표는 데이터 시트로 복사하지 않습니다. 암호를 제거한 뒤 가져오세요".into());
                }
                let (range, generated) = self.workbook_source_range(name, *promote_headers)?;
                let info = self.data.import_range(&range, &target, true).map_err(|e| e.to_string())?;
                let columns: Vec<String> = info.columns.iter().map(|c| c.name.clone()).collect();
                // Generated names (`Column1`, …) went in as written; CellX may
                // still have changed a duplicate. Map back by position.
                let renames = columns
                    .iter()
                    .zip(&generated)
                    .filter(|(a, b)| a != b)
                    .map(|(a, b)| (a.clone(), b.clone()))
                    .collect();
                return Ok((target, columns, renames, true));
            }
            QuerySource::CsvFile { path, delimiter, promote_headers, encoding } => {
                let path = file(path)?;
                // Power Query reads every line as data and names the columns
                // `Column1`, …; `Table.PromoteHeaders` (folded into the
                // source) takes the first line instead.
                let options = CsvOptions { delimiter: delimiter.clone(), header: Some(*promote_headers) };
                let info = self
                    .data
                    .import_csv_with_options(&path, &target, locale, csv_encoding(*encoding), &options)
                    .map_err(|e| e.to_string())?;
                let columns: Vec<String> = info.columns.iter().map(|c| c.name.clone()).collect();
                let renames = if *promote_headers { Vec::new() } else { generated_renames(&columns) };
                return Ok((target, columns, renames, true));
            }
            QuerySource::ExcelFile { path, item, kind, promote_headers } => {
                let Some(item) = item else { return Err("통합 문서에서 시트를 고르지 않은 원본입니다".into()) };
                let path = file(path)?;
                match kind.as_deref() {
                    None | Some("Sheet") => {}
                    Some(kind @ ("Table" | "DefinedName")) => {
                        // Read the other workbook the way the open one is read
                        // for `Excel.CurrentWorkbook`: a table's [Data] has its
                        // header names, a defined name's has `Column1`, ….
                        let model = crate::workbook::load_xlsx(&path).map_err(|e| e.to_string())?;
                        let (range, generated) = source_range(&model, item, *promote_headers, Some(kind))?;
                        let info = self.data.import_range(&range, &target, true).map_err(|e| e.to_string())?;
                        let columns: Vec<String> = info.columns.iter().map(|c| c.name.clone()).collect();
                        let renames = columns
                            .iter()
                            .zip(&generated)
                            .filter(|(a, b)| a != b)
                            .map(|(a, b)| (a.clone(), b.clone()))
                            .collect();
                        return Ok((target, columns, renames, true));
                    }
                    Some(other) => return Err(format!("다른 파일의 {other}({item})는 가져올 수 없습니다. 시트·표·이름 범위만 됩니다")),
                }
                let info = self
                    .data
                    .import_spreadsheet(&path, &target, Some(item), *promote_headers)
                    .map_err(|e| e.to_string())?;
                let columns: Vec<String> = info.columns.iter().map(|c| c.name.clone()).collect();
                let renames = if *promote_headers { Vec::new() } else { generated_renames(&columns) };
                return Ok((target, columns, renames, true));
            }
            QuerySource::Database { function, .. } => {
                let table = options.database_sources.get(&query.name).cloned().unwrap_or_else(|| {
                    Err(format!("데이터베이스 원본({function})의 연결 정보(사용자·비밀번호)가 없습니다"))
                })?;
                let info = self.data.table_info(&table).map_err(|e| e.to_string())?;
                return Ok((table, info.columns.into_iter().map(|c| c.name).collect(), Vec::new(), true));
            }
            QuerySource::Unsupported { .. } => Err("CellX가 읽을 수 없는 원본입니다".into()),
        }
    }

    /// The cells of a table or named range of this workbook as a range whose
    /// first row holds the column names Power Query gives, and those names.
    fn workbook_source_range(&self, name: &str, promote: bool) -> std::result::Result<(Range<Data>, Vec<String>), String> {
        source_range(self.model(), name, promote, None)
    }
}

/// Renames from the columns of a source read without a header row to the
/// names Power Query gives them (`Column1`, …), by position. Last column
/// first, so a name is free before another column takes it (`column0` →
/// `Column1` while `column1` still exists would clash: names ignore case).
fn generated_renames(columns: &[String]) -> Vec<(String, String)> {
    columns
        .iter()
        .enumerate()
        .rev()
        .map(|(i, c)| (c.clone(), format!("Column{}", i + 1)))
        .filter(|(a, b)| a != b)
        .collect()
}

/// The cells of a table (`kind` "Table") or defined name ("DefinedName") of
/// `model` (`None`: either, a table first) as a range whose first row holds
/// the column names Power Query gives, and those names.
fn source_range(
    model: &Model<'_>,
    name: &str,
    promote: bool,
    kind: Option<&str>,
) -> std::result::Result<(Range<Data>, Vec<String>), String> {
    let book = &model.workbook;
    let (sheet, r0, c0, r1, c1, header) = if let Some(table) = book
        .tables
        .values()
        .filter(|_| kind != Some("DefinedName"))
        .find(|t| t.name.eq_ignore_ascii_case(name) || t.display_name.eq_ignore_ascii_case(name))
    {
        let sheet = book
            .worksheets
            .iter()
            .position(|w| w.name == table.sheet_name)
            .ok_or_else(|| format!("표({name})의 시트가 없습니다"))?;
        let (_, r0, c0, r1, c1) =
            crate::extras::parse_range(&table.reference).ok_or_else(|| format!("표({name})의 범위를 읽지 못했습니다"))?;
        (sheet as u32, r0, c0, r1 - table.totals_row_count as i32, c1, table.header_row_count > 0)
    } else if let Some(defined) =
        book.defined_names.iter().filter(|_| kind != Some("Table")).find(|d| d.name.eq_ignore_ascii_case(name))
    {
        let (sheet_name, r0, c0, r1, c1) = crate::extras::parse_range(&defined.formula)
            .ok_or_else(|| format!("이름({name})이 셀 범위가 아닙니다"))?;
        let sheet = match sheet_name {
            Some(s) => book.worksheets.iter().position(|w| w.name.eq_ignore_ascii_case(&s)),
            None => defined.sheet_id.and_then(|id| book.worksheets.iter().position(|w| w.sheet_id == id)),
        }
        .ok_or_else(|| format!("이름({name})의 시트가 없습니다"))?;
        (sheet as u32, r0, c0, r1, c1, false)
    } else {
        return Err(format!("통합 문서에 표나 이름 범위가 없습니다: {name}"));
    };

    let cell = |row: i32, col: i32| -> Data {
        match model.get_cell_value_by_index(sheet, row, col) {
            Ok(CellValue::Number(n)) => {
                let date = model
                    .get_style_for_cell(sheet, row, col)
                    .is_ok_and(|s| ironcalc_base::formatter::lexer::is_likely_date_number_format(&s.num_fmt));
                if date {
                    Data::DateTime(ExcelDateTime::new(n, ExcelDateTimeType::DateTime, false))
                } else {
                    Data::Float(n)
                }
            }
            Ok(CellValue::String(s)) if !s.is_empty() => Data::String(s),
            Ok(CellValue::Boolean(b)) => Data::Bool(b),
            _ => Data::Empty,
        }
    };
    let label = |row: i32, col: i32| -> String {
        model.get_formatted_cell_value(sheet, row, col).unwrap_or_default().trim().to_string()
    };
    let width = (c1 - c0 + 1).max(0) as usize;
    let mut first = r0;
    let mut names: Vec<String> = (0..width).map(|i| format!("Column{}", i + 1)).collect();
    // Power Query names a blank header `Column<n>` too.
    let take_header = |row: i32, names: &mut Vec<String>| {
        for (i, name) in names.iter_mut().enumerate() {
            let text = label(row, c0 + i as i32);
            if !text.is_empty() {
                *name = text;
            }
        }
    };
    if header {
        take_header(first, &mut names);
        first += 1;
    }
    if promote {
        if first > r1 {
            return Err(format!("머리글로 올릴 행이 없습니다: {name}"));
        }
        names = (0..width).map(|i| format!("Column{}", i + 1)).collect();
        take_header(first, &mut names);
        first += 1;
    }
    let height = (r1 - first + 1).max(0) as u32;
    let mut range = Range::new((0, 0), (height, width.saturating_sub(1) as u32));
    for (i, name) in names.iter().enumerate() {
        range.set_value((0, i as u32), Data::String(name.clone()));
    }
    for row in first..=r1 {
        for col in c0..=c1 {
            let value = cell(row, col);
            if value != Data::Empty {
                range.set_value(((row - first + 1) as u32, (col - c0) as u32), value);
            }
        }
    }
    Ok((range, names))
}

impl Workbook {
    /// Explicit import only. Copy matching worksheet tables into a new model,
    /// never infer external connections or reinterpret the source's formulas.
    pub fn from_xlsx_model(path: &std::path::Path) -> Result<Self> {
        let bytes = std::fs::read(path)?;
        let xml = crate::ooxml::workbook_xml(&bytes)
            .ok_or_else(|| CellxError::Xlsx("workbook.xml".into()))?;
        let model = crate::workbook::model_from_xlsx_bytes(&bytes, "Source")?;
        Self::from_model_relationships(&model, &xml)
    }

    fn from_model_relationships(source: &Model<'_>, xml: &str) -> Result<Self> {
        const NS: &str = "http://schemas.microsoft.com/office/spreadsheetml/2010/11/main";
        let doc = roxmltree::Document::parse(xml).map_err(|e| CellxError::Xlsx(e.to_string()))?;
        let mut wb = Self::new()?;
        for relation in doc.descendants().filter(|n| n.has_tag_name((NS, "dataModel")))
            .flat_map(|n| n.children().filter(|c| c.has_tag_name((NS, "modelRelationships"))))
            .flat_map(|n| n.children().filter(|c| c.has_tag_name((NS, "modelRelationship")))) {
            let attr = |key: &str| relation.attribute(key).filter(|v| !v.is_empty())
                .ok_or_else(|| CellxError::Xlsx(format!("modelRelationship: {key}")));
            let (from, to) = (attr("fromTable")?, attr("toTable")?);
            for name in [from, to] {
                if !wb.data.has_table(name) {
                    let (range, _) = source_range(source, name, false, Some("Table")).map_err(CellxError::Xlsx)?;
                    wb.data.import_range(&range, name, true)?;
                }
            }
            wb.add_relationship(from, attr("fromColumn")?, to, attr("toColumn")?)?;
        }
        if wb.data_model().relationships.is_empty() {
            return Err(CellxError::Xlsx("x15:modelRelationships".into()));
        }
        Ok(wb)
    }
}

#[cfg(test)]
mod tests {
    use super::super::m::parse_section;
    use super::*;
    use crate::value::Scalar;

    fn mashup(section: &str) -> Mashup {
        Mashup { part: String::new(), section: "Section1".into(), queries: parse_section(section).unwrap(), settings: HashMap::new() }
    }

    fn names(order: &[(usize, bool)], m: &Mashup) -> Vec<String> {
        order.iter().map(|(i, dep)| format!("{}{}", m.queries[*i].name, if *dep { "*" } else { "" })).collect()
    }

    fn scalar(wb: &Workbook, sql: &str) -> Scalar {
        wb.data_store().scalar(sql, &[]).unwrap()
    }

    #[test]
    fn a_database_query_runs_its_steps_on_the_connection_sheet() {
        let m = mashup(
            r#"section Section1;
shared Big = let Source = Sql.Database("srv", "db"), t = Source{[Schema="dbo",Item="Sales"]}[Data], Kept = Table.SelectRows(t, each [qty] > 1), Cut = Table.SelectColumns(Kept, {"name"}) in Cut;"#,
        );
        let mut wb = Workbook::new().unwrap();
        let without = wb.apply_power_queries(&m, &["Big".into()], &ApplyOptions::default()).unwrap();
        assert!(without[0].error.as_ref().unwrap().contains("Sql.Database"), "{without:?}");

        let csv = std::env::temp_dir().join(format!("cellx-pq-db-{}.csv", std::process::id()));
        std::fs::write(&csv, "name,qty\npen,3\nink,1\n").unwrap();
        wb.import_data_with_locale(&csv, "Big_src", "en-US").unwrap();
        let _ = std::fs::remove_file(&csv);
        let options = ApplyOptions {
            database_sources: HashMap::from([("Big".to_string(), Ok("Big_src".to_string()))]),
            ..Default::default()
        };
        let results = wb.apply_power_queries(&m, &["Big".into()], &options).unwrap();
        assert!(results[0].is_complete(), "{results:?}");
        assert_eq!(results[0].rows, Some(1));
        assert_eq!(results[0].source_sheet.as_deref(), Some("Big_src"));
        assert_eq!(results[0].pipeline.as_ref().unwrap().pipeline.source_table, "Big_src");

        // A failed fetch is that query's error.
        let failed = ApplyOptions {
            database_sources: HashMap::from([("Big".to_string(), Err("password rejected".to_string()))]),
            ..Default::default()
        };
        let results = wb.apply_power_queries(&m, &["Big".into()], &failed).unwrap();
        assert_eq!(results[0].error.as_deref(), Some("password rejected"));
    }

    /// Region / Amount / Day as an Excel table `Sales` on A1:C5 with a totals row.
    #[test]
    fn import_only_model_relationships_backed_by_named_tables() {
        use crate::workbook::CellRange;
        let mut source = Workbook::new().unwrap();
        source.set_inputs(0, &[(1,1,"pid".into()),(2,1,"7".into()),(1,4,"id".into()),(2,4,"7".into())]).unwrap();
        let mut names = Vec::new();
        for c in [1, 4] {
            names.push(source.create_table(0, CellRange {r0:1,c0:c,r1:2,c1:c}, true, "TableStyleMedium2").unwrap().name);
        }
        let xml = format!(r#"<workbook xmlns:x15="http://schemas.microsoft.com/office/spreadsheetml/2010/11/main"><x15:dataModel><x15:modelRelationships><x15:modelRelationship fromTable="{}" fromColumn="pid" toTable="{}" toColumn="id"/></x15:modelRelationships></x15:dataModel></workbook>"#, names[0],names[1]);
        let mut result = Workbook::from_model_relationships(source.model(), &xml).unwrap();
        assert_eq!(result.tables().unwrap().len(), 2);
        assert_eq!(result.data_model().relationships.len(), 1);
        assert!(Workbook::from_model_relationships(source.model(), &xml.replace(&names[0], "External")).is_err());
    }

    fn workbook_with_table() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        let rows = [
            ["Region", "Amount", "Day"],
            ["East", "120", "2024-01-15"],
            ["West", "80", "2024-01-16"],
            ["East", "300", "2024-02-01"],
            ["Total", "500", ""],
        ];
        for (r, row) in rows.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                if !v.is_empty() {
                    wb.set_input(0, r as i32 + 1, c as i32 + 1, v).unwrap();
                }
            }
        }
        let sheet_name = wb.sheet_names()[0].clone();
        wb.model_mut().workbook.tables.insert(
            "Sales".into(),
            ironcalc_base::types::Table {
                name: "Sales".into(),
                display_name: "Sales".into(),
                sheet_name,
                reference: "A1:C5".into(),
                totals_row_count: 1,
                header_row_count: 1,
                header_row_dxf_id: None,
                data_dxf_id: None,
                totals_row_dxf_id: None,
                columns: Vec::new(),
                style_info: ironcalc_base::types::TableStyleInfo {
                    name: None,
                    show_first_column: false,
                    show_last_column: false,
                    show_row_stripes: true,
                    show_column_stripes: false,
                },
                has_filters: false,
            },
        );
        wb
    }

    #[test]
    fn orders_queries_by_reference_and_reports_cycles() {
        let m = mashup(
            r#"section Section1;
shared Final = let Source = Table.NestedJoin(Clean, {"K"}, Lookup, {"K"}, "L", JoinKind.LeftOuter) in Source;
shared Clean = let Source = Raw, Kept = Table.FirstN(Source, 3) in Kept;
shared Raw = Excel.CurrentWorkbook(){[Name="T"]}[Content];
shared Lookup = let Raw = Excel.CurrentWorkbook(){[Name="L"]}[Content] in Raw;
shared Other = Excel.CurrentWorkbook(){[Name="O"]}[Content];"#,
        );
        assert_eq!(query_dependencies(&m.queries[0], &["Final", "Clean", "Raw", "Lookup", "Other"]), vec!["Clean", "Lookup"]);
        // `Lookup` binds a step named `Raw`, which is not the query `Raw`.
        assert!(query_dependencies(&m.queries[3], &["Raw", "Lookup"]).is_empty());
        let order = query_order(&m.queries, &["Final".into()]).unwrap();
        assert_eq!(names(&order, &m), vec!["Raw*", "Clean*", "Lookup*", "Final"]);
        let order = query_order(&m.queries, &["Raw".into(), "Clean".into()]).unwrap();
        assert_eq!(names(&order, &m), vec!["Raw", "Clean"]);
        assert!(query_order(&m.queries, &["Nope".into()]).is_err());

        let cyclic = mashup(
            "section Section1; shared A = let S = B in S; shared B = let S = Table.Combine({C, A}) in S; shared C = 1; shared D = 2;",
        );
        let error = query_order(&cyclic.queries, &["D".into(), "A".into()]).unwrap_err().to_string();
        assert!(error.contains("A → B → A"), "{error}");
    }

    #[test]
    fn applies_workbook_table_queries_in_reference_order() {
        let mut wb = workbook_with_table();
        let m = mashup(
            r#"section Section1;
shared Summary = let
    Source = Big,
    Grouped = Table.Group(Source, {"Area"}, {{"Total", each List.Sum([Amount]), type number}})
in
    Grouped;
shared Big = let
    Source = Excel.CurrentWorkbook(){[Name="Sales"]}[Content],
    #"Changed Type" = Table.TransformColumnTypes(Source, {{"Amount", type number}, {"Day", type date}}),
    Filtered = Table.SelectRows(#"Changed Type", each [Amount] > 100),
    Renamed = Table.RenameColumns(Filtered, {{"Region", "Area"}})
in
    Renamed;"#,
        );
        let results = wb.apply_power_queries(&m, &["Summary".into()], &ApplyOptions::default()).unwrap();
        assert_eq!(results.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), vec!["Big", "Summary"]);
        let big = &results[0];
        assert!(big.is_complete(), "{big:?}");
        assert!(big.dependency);
        assert_eq!(big.source_sheet.as_deref(), Some("Big_src"));
        assert_eq!(big.rows, Some(2));
        // The totals row is not data; the header row named the columns.
        assert_eq!(scalar(&wb, "SELECT count(*) FROM Big_src"), Scalar::Number(3.0));
        assert_eq!(scalar(&wb, "SELECT data_type FROM information_schema.columns WHERE table_name = 'Big_src' AND column_name = 'Day'"), Scalar::Text("DATE".into()));
        let pipeline = big.pipeline.as_ref().unwrap();
        assert_eq!(pipeline.name, "Big");
        assert_eq!(pipeline.pipeline.source_table, "Big_src");
        // The original M code and, per recipe step, the M step it came from.
        let origin = pipeline.power_query.as_ref().unwrap();
        assert_eq!(origin.query, "Big");
        assert!(origin.m_code.contains("Table.SelectRows(#\"Changed Type\""), "{}", origin.m_code);
        assert_eq!(origin.step_names.len(), pipeline.pipeline.steps.len());
        assert_eq!(origin.step_names.last().map(String::as_str), Some("Renamed"));
        assert!(origin.step_names.iter().any(|n| n == "Filtered"), "{:?}", origin.step_names);
        assert_eq!(origin.stopped_at, None);
        // Kept in the project file; recipes made in CellX have no origin.
        let json = serde_json::to_value(pipeline).unwrap();
        assert_eq!(json["power_query"]["query"], "Big");
        let back: SavedPipeline = serde_json::from_value(json).unwrap();
        assert_eq!(&back, pipeline);
        let plain: SavedPipeline = serde_json::from_value(serde_json::json!({
            "id": "p", "name": "p", "pipeline": {"source_table": "t", "steps": []}
        }))
        .unwrap();
        assert_eq!(plain.power_query, None);
        assert!(serde_json::to_value(&plain).unwrap().get("power_query").is_none());

        let summary = &results[1];
        assert!(summary.is_complete(), "{summary:?}");
        assert!(!summary.dependency);
        assert_eq!(summary.source_sheet, None);
        assert_eq!(summary.pipeline.as_ref().unwrap().pipeline.source_table, "Big");
        assert_eq!(scalar(&wb, "SELECT \"Total\" FROM Summary WHERE \"Area\" = 'East'"), Scalar::Number(420.0));
    }

    #[test]
    fn date_filters_concatenation_and_pivots_on_distinct_values() {
        let mut wb = workbook_with_table();
        let m = mashup(
            r#"section Section1;
shared Recent = let
    Source = Excel.CurrentWorkbook(){[Name="Sales"]}[Content],
    Typed = Table.TransformColumnTypes(Source, {{"Amount", type number}, {"Day", type date}}),
    Filtered = Table.SelectRows(Typed, each [Day] >= #date(2024, 1, 16)),
    Copy = Table.DuplicateColumn(Filtered, "Region", "Copy"),
    Label = Table.AddColumn(Copy, "Label", each [Region] & "/" & [Copy])
in
    Label;
shared Pivots = let
    Source = Excel.CurrentWorkbook(){[Name="Sales"]}[Content],
    Typed = Table.TransformColumnTypes(Source, {{"Amount", type number}, {"Day", type date}}),
    Month = Table.AddColumn(Typed, "Month", each Date.Month([Day]), Int64.Type),
    Kept = Table.SelectColumns(Month, {"Region", "Month", "Amount"}),
    ByMonth = Table.Pivot(Table.TransformColumnTypes(Kept, {{"Month", type text}}, "ko-KR"), List.Distinct(Table.TransformColumnTypes(Kept, {{"Month", type text}}, "ko-KR")[Month]), "Month", "Amount", List.Sum),
    ByRegion = Table.Pivot(ByMonth, List.Distinct(ByMonth[Region]), "Region", "1", List.Sum)
in
    ByRegion;"#,
        );
        let results = wb.apply_power_queries(&m, &["Recent".into(), "Pivots".into()], &ApplyOptions::default()).unwrap();
        assert!(results.iter().all(|r| r.is_complete()), "{results:?}");
        assert_eq!(results[0].rows, Some(2));
        assert_eq!(scalar(&wb, "SELECT \"Label\" FROM Recent WHERE \"Amount\" = 80"), Scalar::Text("West/West".into()));
        // Month values 1, 2 (first appearance order) became columns, then East, West.
        let pivots = results[1].pipeline.as_ref().unwrap();
        let values: Vec<&Vec<String>> = pivots
            .pipeline
            .steps
            .iter()
            .filter_map(|s| match s {
                TransformStep::PivotColumn { values, .. } => Some(values),
                _ => None,
            })
            .collect();
        assert_eq!(values, vec![&vec!["1".to_string(), "2".to_string()], &vec!["East".to_string(), "West".to_string()]]);
        assert_eq!(scalar(&wb, "SELECT sum(\"East\") + sum(\"West\") * 1000 FROM Pivots"), Scalar::Number(80120.0));
    }

    #[test]
    fn named_range_without_headers_and_promoted_headers() {
        let mut wb = Workbook::new().unwrap();
        for (r, (a, b)) in [("Name", "Qty"), ("pen", "3"), ("ink", "5")].iter().enumerate() {
            wb.set_input(0, r as i32 + 1, 1, a).unwrap();
            wb.set_input(0, r as i32 + 1, 2, b).unwrap();
        }
        let sheet = wb.sheet_names()[0].clone();
        wb.model_mut().new_defined_name("Items", None, &format!("{sheet}!$A$1:$B$3")).unwrap();
        let m = mashup(
            r#"section Section1;
shared Raw = let Source = Excel.CurrentWorkbook(){[Name="Items"]}[Content], Kept = Table.SelectColumns(Source, {"Column2"}) in Kept;
shared Promoted = let Source = Excel.CurrentWorkbook(){[Name="Items"]}[Content], #"Promoted Headers" = Table.PromoteHeaders(Source, [PromoteAllScalars=true]), Typed = Table.TransformColumnTypes(#"Promoted Headers", {{"Qty", Int64.Type}}) in Typed;"#,
        );
        let results = wb.apply_power_queries(&m, &["Raw".into(), "Promoted".into()], &ApplyOptions::default()).unwrap();
        assert!(results.iter().all(|r| r.is_complete()), "{results:?}");
        assert_eq!(results[0].rows, Some(3));
        assert_eq!(scalar(&wb, "SELECT count(*) FROM Raw WHERE \"Column2\" = 'Qty'"), Scalar::Number(1.0));
        assert_eq!(results[1].converted.source_steps, vec!["Source", "Promoted Headers"]);
        assert_eq!(scalar(&wb, "SELECT sum(\"Qty\") FROM Promoted"), Scalar::Number(8.0));
    }

    #[test]
    fn csv_file_source_missing_files_and_blocked_dependents() {
        let dir = std::env::temp_dir().join(format!("cellx-pq-apply-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let csv = dir.join("orders.csv");
        std::fs::write(&csv, "Item,Qty\npen,3\nink,5\ncap,1\n").unwrap();
        let m = mashup(
            r#"section Section1;
shared Orders = let
    Source = Csv.Document(File.Contents("C:\Data\orders.csv"), [Delimiter=",", Columns=2, Encoding=65001, QuoteStyle=QuoteStyle.None]),
    #"Promoted Headers" = Table.PromoteHeaders(Source, [PromoteAllScalars=true]),
    Big = Table.SelectRows(#"Promoted Headers", each [Qty] >= 3)
in
    Big;
shared Gone = let Source = Csv.Document(File.Contents("C:\Data\gone.csv")), P = Table.PromoteHeaders(Source) in P;
shared UsesGone = let Source = Gone in Source;
shared Partial = let Source = Orders, Odd = Table.RemoveRowsWithErrors(Source) in Odd;
shared AfterPartial = let Source = Partial in Source;"#,
        );
        let options = ApplyOptions {
            file_paths: HashMap::from([("C:\\Data\\orders.csv".to_string(), csv.clone())]),
            ..Default::default()
        };
        let mut wb = Workbook::new().unwrap();
        let selected: Vec<String> = ["Orders", "UsesGone", "AfterPartial"].iter().map(|s| s.to_string()).collect();
        let results = wb.apply_power_queries(&m, &selected, &options).unwrap();
        let by = |name: &str| results.iter().find(|r| r.name == name).unwrap();

        assert!(by("Orders").is_complete(), "{:?}", by("Orders"));
        assert_eq!(by("Orders").rows, Some(2));
        assert!(by("Gone").error.as_deref().unwrap().contains("찾을 수 없습니다"));
        assert!(by("Gone").dependency);
        assert!(by("UsesGone").error.as_deref().unwrap().contains("Gone"));
        assert!(by("UsesGone").sheet.is_none());
        // A query that stopped still gets the converted part, but queries
        // that use it are not applied.
        let partial = by("Partial");
        assert_eq!(partial.sheet.as_deref(), Some("Partial"));
        assert!(!partial.is_complete());
        assert_eq!(partial.converted.stopped.as_ref().unwrap().name, "Odd");
        let origin = partial.pipeline.as_ref().unwrap().power_query.as_ref().unwrap();
        assert_eq!(origin.stopped_at.as_deref(), Some("Odd"));
        assert!(origin.m_code.contains("Odd"));
        assert!(by("AfterPartial").error.is_some());
        assert!(!wb.data_store().has_table("AfterPartial"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn excel_file_sheet_source_without_headers_uses_column_numbers() {
        let dir = std::env::temp_dir().join(format!("cellx-pq-apply-x-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("src.xlsx");
        let mut other = Workbook::new().unwrap();
        for (r, (a, b)) in [("a", "1"), ("b", "2")].iter().enumerate() {
            other.set_input(0, r as i32 + 1, 1, a).unwrap();
            other.set_input(0, r as i32 + 1, 2, b).unwrap();
        }
        other.save_xlsx(&path).unwrap();
        let sheet = other.sheet_names()[0].clone();
        let m = mashup(&format!(
            r#"section Section1;
shared X = let
    Source = Excel.Workbook(File.Contents("{}"), null, true),
    Sheet = Source{{[Item="{sheet}",Kind="Sheet"]}}[Data],
    Renamed = Table.RenameColumns(Sheet, {{{{"Column2", "N"}}}})
in
    Renamed;
shared T = let Source = Excel.Workbook(File.Contents("{}")), Tbl = Source{{[Item="Tbl",Kind="Table"]}}[Data] in Tbl;"#,
            path.display(),
            path.display()
        ));
        let mut wb = Workbook::new().unwrap();
        let results = wb.apply_power_queries(&m, &["X".into(), "T".into()], &ApplyOptions::default()).unwrap();
        assert!(results[0].is_complete(), "{:?}", results[0]);
        assert_eq!(scalar(&wb, "SELECT sum(\"N\") FROM X"), Scalar::Number(3.0));
        assert!(results[1].error.as_deref().unwrap().contains("Tbl"), "{:?}", results[1]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn csv_without_promoted_headers_and_fixed_delimiter() {
        let dir = std::env::temp_dir().join(format!("cellx-pq-apply-csv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let csv = dir.join("semi.csv");
        // Detection alone could take `,` (it appears on every line too).
        std::fs::write(&csv, "a,1;10;x\nb,2;20;y\nc,3;30;z\n").unwrap();
        let tab = dir.join("tab.txt");
        std::fs::write(&tab, "Item\tQty\npen\t3\nink\t5\n").unwrap();
        let m = mashup(
            r##"section Section1;
shared Raw = let
    Source = Csv.Document(File.Contents("C:\Data\semi.csv"), [Delimiter=";", Columns=3, Encoding=65001, QuoteStyle=QuoteStyle.None]),
    Kept = Table.SelectColumns(Source, {"Column1", "Column2"}),
    Typed = Table.TransformColumnTypes(Kept, {{"Column2", Int64.Type}})
in
    Typed;
shared Tab = let
    Source = Csv.Document(File.Contents("C:\Data\tab.txt"), [Delimiter="#(tab)", Columns=2, Encoding=65001]),
    #"Promoted Headers" = Table.PromoteHeaders(Source, [PromoteAllScalars=true])
in
    #"Promoted Headers";"##,
        );
        let options = ApplyOptions {
            file_paths: HashMap::from([
                ("C:\\Data\\semi.csv".to_string(), csv.clone()),
                ("C:\\Data\\tab.txt".to_string(), tab.clone()),
            ]),
            ..Default::default()
        };
        let mut wb = Workbook::new().unwrap();
        let results = wb.apply_power_queries(&m, &["Raw".into(), "Tab".into()], &options).unwrap();
        assert!(results.iter().all(|r| r.is_complete()), "{results:?}");
        assert_eq!(results[0].rows, Some(3));
        assert_eq!(scalar(&wb, "SELECT \"Column1\" FROM Raw WHERE \"Column2\" = 20"), Scalar::Text("b,2".into()));
        // Renames CellX added before the converted steps have no M step name.
        let raw = results[0].pipeline.as_ref().unwrap();
        let origin = raw.power_query.as_ref().unwrap();
        assert_eq!(origin.step_names.len(), raw.pipeline.steps.len());
        assert_eq!(origin.step_names.first().map(String::as_str), Some(""));
        assert_eq!(origin.step_names.last().map(String::as_str), Some("Typed"));
        assert_eq!(scalar(&wb, "SELECT sum(\"Qty\") FROM Tab"), Scalar::Number(8.0));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn csv_fixed_width_delimiter_is_not_a_csv_source() {
        let m = mashup(
            r#"section Section1;
shared W = let Source = Csv.Document(File.Contents("C:\a.txt"), 2, {0, 5}, ExtraValues.Ignore, 65001) in Source;
shared R = let Source = Csv.Document(File.Contents("C:\a.txt"), [Delimiter={0, 5}]) in Source;
shared N = let Source = Csv.Document(File.Contents("C:\a.txt"), {"Item", "Qty"}) in Source;
shared C = let Source = Csv.Document(File.Contents("C:\a.txt"), [Delimiter="|", Columns=2]) in Source;"#,
        );
        let source = |i: usize| convert_query(&m.queries[i], &ConvertContext::default()).source;
        for i in 0..3 {
            assert!(!matches!(source(i), QuerySource::CsvFile { .. }), "{:?}", source(i));
        }
        assert!(matches!(source(3), QuerySource::CsvFile { delimiter: Some(d), .. } if d == "|"));
    }

    #[test]
    fn excel_file_table_and_defined_name_sources() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pq_sources.xlsx");
        let m = mashup(&format!(
            r#"section Section1;
shared Stock = let
    Source = Excel.Workbook(File.Contents("{p}"), null, true),
    Stock_Table = Source{{[Item="Stock",Kind="Table"]}}[Data],
    Big = Table.SelectRows(Stock_Table, each [Qty] >= 3)
in
    Big;
shared Pairs = let
    Source = Excel.Workbook(File.Contents("{p}"), null, true),
    Pairs_DefinedName = Source{{[Item="Pairs",Kind="DefinedName"]}}[Data],
    Renamed = Table.RenameColumns(Pairs_DefinedName, {{{{"Column2", "N"}}}})
in
    Renamed;
shared WrongKind = let
    Source = Excel.Workbook(File.Contents("{p}")),
    T = Source{{[Item="Pairs",Kind="Table"]}}[Data]
in
    T;"#,
            p = path.display()
        ));
        let mut wb = Workbook::new().unwrap();
        let selected: Vec<String> = ["Stock", "Pairs", "WrongKind"].iter().map(|s| s.to_string()).collect();
        let results = wb.apply_power_queries(&m, &selected, &ApplyOptions::default()).unwrap();
        assert!(results[0].is_complete(), "{:?}", results[0]);
        assert_eq!(results[0].rows, Some(2));
        assert_eq!(scalar(&wb, "SELECT sum(\"Qty\") FROM Stock"), Scalar::Number(8.0));
        assert!(results[1].is_complete(), "{:?}", results[1]);
        assert_eq!(scalar(&wb, "SELECT sum(\"N\") FROM Pairs"), Scalar::Number(30.0));
        assert_eq!(scalar(&wb, "SELECT \"Column1\" FROM Pairs WHERE \"N\" = 10"), Scalar::Text("x".into()));
        // A defined name is not found as a table.
        assert!(results[2].error.as_deref().unwrap().contains("Pairs"), "{:?}", results[2]);
    }
}
