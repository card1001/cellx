//! 데이터 → Power Query 가져오기: the queries of the opened xlsx and applying
//! them as data sheets and saved recipes (docs/design/power-query.md 5단계).
use std::collections::HashMap;
use std::path::PathBuf;

use cellx_core::powerquery::{
    convert_query, data_sheet_name, query_dependencies, AppliedQuery, ApplyOptions, ConvertContext, ConvertedQuery,
    Mashup, QuerySource, NEEDS_COLUMNS, NEEDS_DATA,
};
use serde::Serialize;
use tauri::State;

use crate::commands::{active_locale, err, lock, AppState, CmdResult};

/// One or more M steps converted together.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PqStepView {
    pub names: Vec<String>,
    pub code: String,
    /// CellX steps made from it (0: no effect in CellX, such as `Table.Buffer`).
    pub transforms: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PqStoppedView {
    pub name: String,
    pub code: String,
    pub reason: String,
    /// Stopped only because the source's columns are not known yet: applying
    /// reads the source and converts again.
    pub needs_columns: bool,
}

/// Where a query's rows come from, for display.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PqSourceView {
    /// `workbook_table`, `csv`, `excel`, `database`, `query` or `unsupported`.
    pub kind: &'static str,
    /// Table/range name, file path, database function or query name.
    pub detail: String,
    /// The file path written in the M code, for a file source.
    pub file: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PqQueryView {
    pub name: String,
    pub code: String,
    /// Excel loads it to a worksheet table.
    pub load_to_sheet: bool,
    pub target_table: Option<String>,
    pub load_to_data_model: bool,
    /// Selected when the dialog opens: loaded somewhere in Excel (or every
    /// query when the file keeps no load settings).
    pub selected: bool,
    /// The data sheet it becomes.
    pub sheet: String,
    /// Other queries it uses (applied with it).
    pub uses: Vec<String>,
    pub source: PqSourceView,
    pub steps: Vec<PqStepView>,
    pub stopped: Option<PqStoppedView>,
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PqAppliedView {
    pub name: String,
    pub dependency: bool,
    pub complete: bool,
    pub sheet: Option<String>,
    pub source_sheet: Option<String>,
    pub rows: Option<u64>,
    pub pipeline_id: Option<String>,
    pub error: Option<String>,
    pub steps: Vec<PqStepView>,
    pub stopped: Option<PqStoppedView>,
    pub skipped: Vec<String>,
}

fn source_view(source: &QuerySource) -> PqSourceView {
    let (kind, detail, file) = match source {
        QuerySource::WorkbookTable { name, .. } => ("workbook_table", name.clone(), None),
        QuerySource::CsvFile { path, .. } => ("csv", path.clone(), Some(path.clone())),
        QuerySource::ExcelFile { path, item, .. } => {
            let detail = match item {
                Some(item) => format!("{path} [{item}]"),
                None => path.clone(),
            };
            ("excel", detail, Some(path.clone()))
        }
        QuerySource::Database { function, arguments, .. } => {
            ("database", format!("{function}({})", arguments.join(", ")), None)
        }
        QuerySource::Query { name } => ("query", name.clone(), None),
        QuerySource::Unsupported { code } => ("unsupported", code.clone(), None),
    };
    PqSourceView { kind, detail, file }
}

fn steps_view(converted: &ConvertedQuery) -> (Vec<PqStepView>, Option<PqStoppedView>, Vec<String>) {
    let steps = converted
        .steps
        .iter()
        .map(|s| PqStepView { names: s.names.clone(), code: s.code.clone(), transforms: s.transforms.len() })
        .collect();
    let stopped = converted.stopped.as_ref().map(|s| PqStoppedView {
        name: s.name.clone(),
        code: s.code.clone(),
        reason: s.reason.clone(),
        // Both are worked out when the query is applied.
        needs_columns: s.reason == NEEDS_COLUMNS || s.reason == NEEDS_DATA,
    });
    (steps, stopped, converted.skipped.clone())
}

/// The queries of `mashup` as the dialog lists them, converted without the
/// sources' columns (applying reads the sources and converts again).
pub fn query_views(mashup: &Mashup) -> Vec<PqQueryView> {
    let names: Vec<&str> = mashup.queries.iter().map(|q| q.name.as_str()).collect();
    let no_settings = mashup.settings.is_empty();
    mashup
        .queries
        .iter()
        .map(|query| {
            let settings = mashup.settings.get(&query.name).cloned().unwrap_or_default();
            let converted = convert_query(query, &ConvertContext::default());
            let (steps, stopped, skipped) = steps_view(&converted);
            PqQueryView {
                name: query.name.clone(),
                code: query.code.clone(),
                load_to_sheet: settings.load_to_sheet,
                target_table: settings.target_table.clone(),
                load_to_data_model: settings.load_to_data_model,
                selected: no_settings || settings.load_to_sheet || settings.load_to_data_model,
                sheet: data_sheet_name(&query.name),
                uses: query_dependencies(query, &names),
                source: source_view(&converted.source),
                steps,
                stopped,
                skipped,
            }
        })
        .collect()
}

pub fn applied_view(applied: &AppliedQuery) -> PqAppliedView {
    let (steps, stopped, skipped) = steps_view(&applied.converted);
    PqAppliedView {
        name: applied.name.clone(),
        dependency: applied.dependency,
        complete: applied.is_complete(),
        sheet: applied.sheet.clone(),
        source_sheet: applied.source_sheet.clone(),
        rows: applied.rows,
        pipeline_id: applied.pipeline.as_ref().map(|p| p.id.clone()),
        error: applied.error.clone(),
        steps,
        stopped,
        skipped,
    }
}

/// The Power Query queries of the opened xlsx (empty when it has none).
#[tauri::command]
pub async fn power_queries(state: State<'_, AppState>) -> CmdResult<Vec<PqQueryView>> {
    let book = lock(&state)?;
    Ok(book.mashup.as_ref().map(query_views).unwrap_or_default())
}

/// Applies the `selected` queries (and the queries they use): each becomes a
/// data sheet, and its recipe is saved with the project's pipelines (same id
/// replaces). `file_paths` maps a path written in the M code to where that
/// file is now.
#[tauri::command]
pub async fn apply_power_queries(
    state: State<'_, AppState>,
    selected: Vec<String>,
    file_paths: HashMap<String, String>,
) -> CmdResult<Vec<PqAppliedView>> {
    let mut book = lock(&state)?;
    let mashup = book.mashup.clone().ok_or_else(|| "이 통합 문서에는 Power Query 쿼리가 없습니다".to_string())?;
    if selected.is_empty() {
        return Err("가져올 쿼리를 고르세요".into());
    }
    let options = ApplyOptions {
        file_paths: file_paths
            .into_iter()
            .filter(|(_, to)| !to.trim().is_empty())
            .map(|(from, to)| (from, PathBuf::from(to)))
            .collect(),
        locale: active_locale(),
    };
    let results = book.wb.apply_power_queries(&mashup, &selected, &options).map_err(err)?;
    let mut changed = false;
    for applied in &results {
        changed |= applied.source_sheet.is_some() || applied.sheet.is_some();
        if let Some(saved) = &applied.pipeline {
            match book.pipelines.iter_mut().find(|p| p.id == saved.id) {
                Some(existing) => *existing = saved.clone(),
                None => book.pipelines.push(saved.clone()),
            }
        }
    }
    book.pipelines.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    if changed {
        book.dirty = true;
        book.edits = book.edits.saturating_add(1);
    }
    Ok(results.iter().map(applied_view).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cellx_core::powerquery::m::parse_section;
    use cellx_core::powerquery::QuerySettings;
    use cellx_core::Workbook;

    fn mashup(section: &str, settings: &[(&str, QuerySettings)]) -> Mashup {
        Mashup {
            part: String::new(),
            section: "Section1".into(),
            queries: parse_section(section).unwrap(),
            settings: settings.iter().map(|(n, s)| (n.to_string(), s.clone())).collect(),
        }
    }

    #[test]
    fn lists_queries_with_load_settings_and_steps() {
        let m = mashup(
            r#"section Section1;
shared Raw = let Source = Csv.Document(File.Contents("C:\d\a.csv"), [Delimiter=",", Encoding=65001]), #"Promoted Headers" = Table.PromoteHeaders(Source), Removed = Table.RemoveColumns(#"Promoted Headers", {"x"}) in Removed;
shared Top = let Source = Raw, Kept = Table.FirstN(Source, 3), Odd = Table.Profile(Kept), After = Odd in After;"#,
            &[("Top", QuerySettings { load_to_sheet: true, target_table: Some("Top".into()), load_to_data_model: false })],
        );
        let views = query_views(&m);
        let raw = &views[0];
        assert!(!raw.selected, "connection-only query is not selected");
        assert_eq!(raw.source.kind, "csv");
        assert_eq!(raw.source.file.as_deref(), Some("C:\\d\\a.csv"));
        // Removing columns needs the column list: applying converts it again.
        assert!(raw.stopped.as_ref().unwrap().needs_columns, "{raw:?}");
        let top = &views[1];
        assert!(top.selected);
        assert_eq!(top.uses, vec!["Raw"]);
        assert_eq!(top.source.kind, "query");
        assert_eq!(top.steps[0].names, vec!["Kept"]);
        let stopped = top.stopped.as_ref().unwrap();
        assert_eq!(stopped.name, "Odd");
        assert!(stopped.code.contains("Table.Profile"));
        assert!(!stopped.needs_columns);
        assert_eq!(top.skipped, vec!["After"]);

        // Without load settings every query starts selected.
        assert!(query_views(&mashup("section Section1; shared A = 1;", &[])).iter().all(|q| q.selected));
    }

    #[test]
    fn applied_view_reports_the_outcome() {
        let dir = std::env::temp_dir().join(format!("cellx-pq-view-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let csv = dir.join("items.csv");
        std::fs::write(&csv, "Name,Qty\npen,3\nink,5\n").unwrap();
        let m = mashup(
            r#"section Section1; shared Items = let Source = Csv.Document(File.Contents("C:\d\items.csv"), [Delimiter=",", Encoding=65001]), #"Promoted Headers" = Table.PromoteHeaders(Source), Kept = Table.SelectColumns(#"Promoted Headers", {"Qty"}) in Kept;"#,
            &[],
        );
        let options = ApplyOptions { file_paths: HashMap::from([("C:\\d\\items.csv".to_string(), csv)]), locale: String::new() };
        let mut wb = Workbook::new().unwrap();
        let results = wb.apply_power_queries(&m, &["Items".into()], &options).unwrap();
        let view = applied_view(&results[0]);
        assert!(view.complete, "{view:?}");
        assert_eq!(view.sheet.as_deref(), Some("Items"));
        assert_eq!(view.rows, Some(2));
        assert_eq!(view.pipeline_id.as_deref(), Some("pq-Items"));
        assert_eq!(view.steps.last().unwrap().names, vec!["Kept"]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
