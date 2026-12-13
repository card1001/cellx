//! 데이터 → Power Query 가져오기: the queries of the opened xlsx and applying
//! them as data sheets and saved recipes (docs/design/power-query.md 5단계).
use std::collections::HashMap;
use std::path::PathBuf;

use cellx_core::powerquery::{
    convert_query, data_sheet_name, database_draft, query_dependencies, query_order, source_sheet_name, AppliedQuery,
    ApplyOptions, ConvertContext, ConvertedQuery, DatabaseDraft, Mashup, QuerySource, NEEDS_COLUMNS, NEEDS_DATA,
};
use cellx_core::project::SavedConnector;
use cellx_run::{credentials, refresh};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::commands::{active_locale, err, lock, AppState, CmdResult};
use crate::connector_commands::fetch_remote_to_temp;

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
    /// The CellX connection a database source can become.
    pub database: Option<DatabaseDraft>,
    /// Why a database source cannot become a connection.
    pub database_error: Option<String>,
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
    let (database, database_error) = match database_draft(source) {
        Some(Ok(draft)) => (Some(draft), None),
        Some(Err(reason)) => (None, Some(reason)),
        None => (None, None),
    };
    PqSourceView { kind, detail, file, database, database_error }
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

/// The account for a database query's connection, from the import dialog.
/// The server and database start as the M code wrote them.
#[derive(Debug, Clone, Deserialize)]
pub struct PqDbLogin {
    /// Id of the new connection; the dialog cancels the fetch with it.
    pub id: String,
    pub server: String,
    pub database: String,
    pub user: String,
    #[serde(default)]
    pub password: String,
    /// Connect without TLS (a password then goes only to this PC).
    #[serde(default)]
    pub tls_off: bool,
}

/// Percent-encodes a user or database name for a connection address.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The connection for a database query: the M code's engine and SQL, the
/// dialog's server, database and user. Its rows go to the query's source sheet.
fn db_connector(query: &str, draft: &DatabaseDraft, login: &PqDbLogin, locale: &str) -> CmdResult<SavedConnector> {
    let server = login.server.trim();
    if login.id.trim().is_empty() || login.id.len() > 80 {
        return Err("연결 ID가 올바르지 않습니다".into());
    }
    if server.is_empty() || server.contains(['/', '@', '?', '#']) {
        return Err("서버 이름이 올바르지 않습니다".into());
    }
    let tls = if login.tls_off { "?sslmode=disable" } else { "" };
    let path = format!(
        "{}://{}@{server}/{}{tls}",
        draft.engine,
        encode(login.user.trim()),
        encode(login.database.trim())
    );
    let connector: SavedConnector = serde_json::from_value(serde_json::json!({
        "id": login.id,
        "name": query.chars().take(40).collect::<String>(),
        "path": path,
        "table_name": source_sheet_name(query),
        "locale": locale,
        "source_type": draft.engine,
        "query": draft.query,
        "credential_ref": format!("db-{}", login.id),
    }))
    .map_err(|e| e.to_string())?;
    refresh::db_source(&connector).map_err(|e| e.to_string())?;
    cellx_connect::check_read_query(&draft.query).map_err(|e| e.to_string())?;
    Ok(connector)
}

/// Checks a database query's login, keeps its password and fetches its rows.
async fn fetch_database(
    query: &str,
    draft: &DatabaseDraft,
    login: &PqDbLogin,
    locale: &str,
) -> CmdResult<(SavedConnector, PathBuf)> {
    let connector = db_connector(query, draft, login, locale)?;
    if !login.password.is_empty() {
        let (_, origin) = refresh::db_source(&connector).map_err(|e| e.to_string())?;
        let key = connector.credential_ref.as_deref().unwrap_or_default();
        credentials::store_secret(key, &origin, &login.password).map_err(|e| e.to_string())?;
    }
    let temp = fetch_remote_to_temp(&connector).await?;
    Ok((connector, temp))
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
    databases: HashMap<String, PqDbLogin>,
) -> CmdResult<Vec<PqAppliedView>> {
    let mashup = lock(&state)?.mashup.clone().ok_or_else(|| "이 통합 문서에는 Power Query 쿼리가 없습니다".to_string())?;
    if selected.is_empty() {
        return Err("가져올 쿼리를 고르세요".into());
    }
    let locale = active_locale();
    // Database rows are fetched without the workbook lock, after the order
    // check, so a reference cycle changes nothing.
    let mut fetched = Vec::new();
    let mut database_sources = HashMap::new();
    for (index, _) in query_order(&mashup.queries, &selected).map_err(err)? {
        let query = &mashup.queries[index];
        let Some(login) = databases.get(&query.name) else { continue };
        let source = convert_query(query, &ConvertContext::default()).source;
        let Some(Ok(draft)) = database_draft(&source) else { continue };
        match fetch_database(&query.name, &draft, login, &locale).await {
            Ok(done) => fetched.push((query.name.clone(), done)),
            Err(error) => {
                database_sources.insert(query.name.clone(), Err(error));
            }
        }
    }
    let mut book = lock(&state)?;
    if book.mashup.as_ref() != Some(&mashup) {
        for (_, (_, temp)) in fetched {
            let _ = std::fs::remove_file(temp);
        }
        return Err("가져오는 동안 다른 통합 문서가 열렸습니다".into());
    }
    let mut connected = false;
    for (name, (mut connector, temp)) in fetched {
        match refresh::import_new_remote(&mut book.wb, &mut connector, &temp) {
            Ok(table) => {
                database_sources.insert(name, Ok(table.name));
                // Importing again replaces the connection of the same sheet,
                // keeping its id for the reports that name it.
                if let Some(old) = book.connectors.iter_mut().find(|c| c.table_name == connector.table_name) {
                    if let Some(key) = old.credential_ref.as_deref().filter(|k| Some(*k) != connector.credential_ref.as_deref()) {
                        let _ = credentials::delete_secret(key);
                    }
                    connector.id = old.id.clone();
                    connector.refresh_minutes = old.refresh_minutes;
                    *old = connector;
                } else {
                    book.connectors.push(connector);
                }
                connected = true;
            }
            Err(error) => {
                database_sources.insert(name, Err(error.to_string()));
            }
        }
    }
    book.connectors.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    let options = ApplyOptions {
        file_paths: file_paths
            .into_iter()
            .filter(|(_, to)| !to.trim().is_empty())
            .map(|(from, to)| (from, PathBuf::from(to)))
            .collect(),
        database_sources,
        locale,
    };
    let results = book.wb.apply_power_queries(&mashup, &selected, &options).map_err(err)?;
    let mut changed = connected;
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
    fn database_queries_offer_a_connection() {
        let m = mashup(
            r#"section Section1; shared Sales = let Source = PostgreSQL.Database("db.local:5433", "shop"), t = Source{[Schema="public",Item="sales"]}[Data] in t;"#,
            &[],
        );
        let source = query_views(&m)[0].source.clone();
        let draft = source.database.unwrap();
        assert_eq!(draft.query, r#"SELECT * FROM "public"."sales""#);
        let login = PqDbLogin {
            id: "c1".into(),
            server: draft.server.clone(),
            database: "내 가게".into(),
            user: "a+b@corp".into(),
            password: String::new(),
            tls_off: true,
        };
        let connector = db_connector("Sales", &draft, &login, "ko-KR").unwrap();
        assert_eq!(connector.table_name, "Sales_src");
        assert_eq!(connector.source_type, "postgres");
        let (address, _) = refresh::db_source(&connector).unwrap();
        assert_eq!((address.host.as_str(), address.port), ("db.local", 5433));
        assert_eq!((address.user.as_str(), address.database.as_str()), ("a+b@corp", "내 가게"));
        // The server text cannot smuggle in an account or parameters.
        let bad = PqDbLogin { server: "x@evil".into(), ..login.clone() };
        assert!(db_connector("Sales", &draft, &bad, "ko-KR").is_err());
        // Only a read query is run.
        let write = DatabaseDraft { query: "DELETE FROM t".into(), ..draft };
        assert!(db_connector("Sales", &write, &login, "ko-KR").is_err());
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
        let options = ApplyOptions { file_paths: HashMap::from([("C:\\d\\items.csv".to_string(), csv)]), locale: String::new(), ..Default::default() };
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
