//! Tauri commands for saved data connections (local files, REST APIs,
//! databases). The refreshing itself is in `cellx_run::refresh`, shared with
//! runs without a window; these commands lock the workbook, call it and keep
//! the connection list.
use std::path::Path;

use cellx_core::data::TableInfo;
use cellx_core::project::SavedConnector;
use cellx_run::{credentials, refresh, Credentials, RefreshError};
use tauri::State;

use crate::commands::AppState;

type CmdResult<T> = Result<T, String>;

/// The app's message for a refresh error: workbook errors in the app's language.
fn run_err(e: RefreshError) -> String {
    match e {
        RefreshError::Core(core) => crate::commands::err(core),
        other => other.to_string(),
    }
}

fn file_fingerprint(path: &Path) -> CmdResult<String> {
    refresh::file_fingerprint(path).map_err(run_err)
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ConnectorStatus {
    pub id: String,
    pub available: bool,
    /// True when the source content differs from the last successful import.
    pub changed: bool,
}

/// Hashing reads every source file in full, so it runs off the UI thread and
/// without the workbook lock: the lock is held only to copy the connector list.
#[tauri::command]
pub async fn data_connector_statuses(state: State<'_, AppState>) -> CmdResult<Vec<ConnectorStatus>> {
    let connectors: Vec<(String, String, String, String, Option<String>)> = {
        let book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
        book.connectors
            .iter()
            .map(|c| (c.id.clone(), c.path.clone(), c.fingerprint.clone(), c.source_type.clone(), c.credential_ref.clone()))
            .collect()
    };
    Ok(connectors
        .into_iter()
        .map(|(id, path, saved, source_type, credential_ref)| {
            if source_type != "local_file" {
                ConnectorStatus { id, available: true, changed: false }
            } else {
                match file_fingerprint(Path::new(&path)) {
                    Ok(current) => ConnectorStatus { id, available: true, changed: saved.is_empty() || saved != current },
                    Err(_) => ConnectorStatus { id, available: false, changed: true },
                }
            }
        })
        .collect())
}

#[tauri::command]
pub async fn data_connectors(state: State<'_, AppState>) -> CmdResult<Vec<SavedConnector>> {
    let book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    Ok(book.connectors.clone())
}

#[tauri::command]
pub async fn save_data_connector(state: State<'_, AppState>, mut connector: SavedConnector) -> CmdResult<TableInfo> {
    if connector.id.trim().is_empty() || connector.id.len() > 80 {
        return Err("연결 ID가 올바르지 않습니다".into());
    }
    if connector.name.trim().is_empty() || connector.name.len() > 120 {
        return Err("연결 이름은 1~120자여야 합니다".into());
    }
    if connector.source_type != "local_file" {
        return Err("원격 연결은 원격 커넥터 명령을 사용해야 합니다".into());
    }
    if connector.path.trim().is_empty() {
        return Err("로컬 파일 경로가 비어 있습니다".into());
    }
    // Store the pre-import digest. If the file changes during import, the next
    // status poll detects the mismatch instead of silently blessing new content.
    // Hashing reads the whole file, so it happens before taking the workbook.
    connector.fingerprint = file_fingerprint(Path::new(&connector.path))?;
    let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    // Inspect the source before import and persist a baseline for future drift checks.
    connector.schema = refresh::source_schema(&mut book.wb, &connector).map_err(run_err)?;
    let table = refresh::import_source(&mut book.wb, &connector).map_err(run_err)?;
    if let Some(existing) = book.connectors.iter_mut().find(|item| item.id == connector.id) {
        *existing = connector;
    } else {
        book.connectors.push(connector);
    }
    book.connectors.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    book.dirty = true;
    book.edits = book.edits.saturating_add(1);
    Ok(table)
}

#[tauri::command]
pub async fn refresh_data_connector(state: State<'_, AppState>, id: String, accept_schema_change: bool) -> CmdResult<TableInfo> {
    let saved_connector = {
        let book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
        book.connectors.iter().find(|item| item.id == id)
            .ok_or_else(|| "저장된 데이터 연결을 찾을 수 없습니다".to_string())?.clone()
    };
    if !accept_schema_change {
        if let Some(table) = refresh_db_incrementally(&state, &saved_connector).await? {
            return Ok(table);
        }
    }
    if saved_connector.source_type != "local_file" {
        // Fetched without the workbook lock; the saved connection is read
        // again afterwards in case it changed meanwhile.
        let temp = fetch_remote_to_temp(&saved_connector).await?;
        let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
        let Some(mut connector) = book.connectors.iter().find(|item| item.id == id).cloned() else {
            let _ = std::fs::remove_file(&temp);
            return Err("저장된 데이터 연결을 찾을 수 없습니다".to_string());
        };
        let table = refresh::apply_remote(&mut book.wb, &mut connector, &temp, accept_schema_change).map_err(run_err)?;
        if let Some(saved) = book.connectors.iter_mut().find(|item| item.id == connector.id) { *saved = connector; }
        book.dirty = true;
        book.edits = book.edits.saturating_add(1);
        return Ok(table);
    }
    let path = saved_connector.path.clone();
    let fingerprint = file_fingerprint(Path::new(&path))?;
    let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    let mut connector = book.connectors.iter().find(|item| item.id == id)
        .ok_or_else(|| "저장된 데이터 연결을 찾을 수 없습니다".to_string())?
        .clone();
    let table = refresh::refresh_file(&mut book.wb, &mut connector, fingerprint, accept_schema_change).map_err(run_err)?;
    if let Some(saved) = book.connectors.iter_mut().find(|item| item.id == connector.id) {
        *saved = connector;
    }
    book.dirty = true;
    book.edits = book.edits.saturating_add(1);
    Ok(table)
}

/// Refreshes a database connection that has a key column by fetching only
/// the rows past the largest key already in its data sheet and adding them.
/// `None`: not such a connection, or nothing imported yet (refresh it all).
async fn refresh_db_incrementally(state: &State<'_, AppState>, connector: &SavedConnector) -> CmdResult<Option<TableInfo>> {
    let delta = {
        let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
        refresh::incremental_plan(&mut book.wb, connector).map_err(run_err)?
    };
    let Some(delta) = delta else { return Ok(None) };
    let temp = fetch_remote_to_temp(&delta).await?;
    let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    let table = refresh::apply_incremental(&mut book.wb, connector, &temp).map_err(run_err)?;
    book.dirty = true;
    book.edits = book.edits.saturating_add(1);
    Ok(Some(table))
}

/// Sets how often a saved connection refreshes on its own (`None`: never).
#[tauri::command]
pub async fn set_connector_refresh(state: State<'_, AppState>, id: String, minutes: Option<u32>) -> CmdResult<Vec<SavedConnector>> {
    if minutes.is_some_and(|m| !(1..=24 * 60).contains(&m)) {
        return Err("새로 고침 간격은 1분에서 24시간 사이여야 합니다".into());
    }
    let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    let connector = book.connectors.iter_mut().find(|item| item.id == id)
        .ok_or_else(|| "저장된 데이터 연결을 찾을 수 없습니다".to_string())?;
    if connector.refresh_minutes != minutes {
        connector.refresh_minutes = minutes;
        book.dirty = true;
        book.edits = book.edits.saturating_add(1);
    }
    Ok(book.connectors.clone())
}

#[tauri::command]
pub async fn delete_data_connector(state: State<'_, AppState>, id: String) -> CmdResult<Vec<SavedConnector>> {
    let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    let before = book.connectors.len();
    let secret_key = book.connectors.iter().find(|item| item.id == id).and_then(|item| item.credential_ref.clone());
    book.connectors.retain(|item| item.id != id);
    if let Some(key) = secret_key { let _ = credentials::delete_secret(&key); }
    if before != book.connectors.len() {
        // Removing a connector does not delete the imported data sheet.
        book.dirty = true;
        book.edits = book.edits.saturating_add(1);
    }
    Ok(book.connectors.clone())
}

#[tauri::command]
pub async fn save_api_connector(state: State<'_, AppState>, mut connector: SavedConnector, token: Option<String>) -> CmdResult<TableInfo> {
    if connector.id.trim().is_empty() || connector.id.len() > 80 { return Err("연결 ID가 올바르지 않습니다".into()); }
    if connector.name.trim().is_empty() || connector.name.len() > 120 { return Err("연결 이름은 1~120자여야 합니다".into()); }
    if !cellx_core::data::is_valid_table_name(&connector.table_name) { return Err("테이블 이름이 올바르지 않습니다".into()); }
    connector.source_type = "rest_api".into();
    if connector.credential_ref.as_deref().unwrap_or("").is_empty() {
        connector.credential_ref = Some(format!("rest-api-{}", connector.id));
    }
    if let Some(secret) = token.filter(|value| !value.trim().is_empty()) {
        let url = reqwest::Url::parse(&connector.path).map_err(|e| format!("API URL이 올바르지 않습니다: {e}"))?;
        if !refresh::may_carry_token(&url) {
            return Err("토큰은 HTTPS 주소로만 보냅니다 (이 PC의 localhost는 예외)".into());
        }
        credentials::store_secret(connector.credential_ref.as_deref().unwrap(), &refresh::url_origin(&url), &secret).map_err(run_err)?;
    }
    let temp = fetch_remote_to_temp(&connector).await?;
    let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    let table = refresh::import_new_remote(&mut book.wb, &mut connector, &temp).map_err(run_err)?;
    if let Some(existing) = book.connectors.iter_mut().find(|item| item.id == connector.id) { *existing = connector; }
    else { book.connectors.push(connector); }
    book.connectors.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    book.dirty = true;
    book.edits = book.edits.saturating_add(1);
    Ok(table)
}

/// Database fetches in progress, by connector id, so the dialog can cancel them.
static RUNNING_FETCHES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<cellx_connect::Cancel>>>> =
    std::sync::LazyLock::new(Default::default);

/// Cancels the database fetch of a connector, if one is running: the server is
/// asked to stop the query, and the data sheet is left as it was.
#[tauri::command]
pub async fn cancel_connector_fetch(id: String) -> CmdResult<bool> {
    let running = RUNNING_FETCHES.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?.get(&id).cloned();
    Ok(running.map(|cancel| cancel.cancel()).is_some())
}

/// Fetches a remote connector's data into a temporary CSV for import, with
/// the app's credentials (the OS store only). A database fetch can be
/// cancelled from the dialog while it runs.
async fn fetch_remote_to_temp(connector: &SavedConnector) -> CmdResult<std::path::PathBuf> {
    let cancel = cellx_connect::Cancel::new();
    let database = refresh::is_database(&connector.source_type);
    if database {
        if let Ok(mut running) = RUNNING_FETCHES.lock() {
            running.insert(connector.id.clone(), cancel.clone());
        }
    }
    let result = refresh::fetch_remote_to_temp(connector, &Credentials::os_store(), &cancel).await;
    if database {
        if let Ok(mut running) = RUNNING_FETCHES.lock() {
            running.remove(&connector.id);
        }
    }
    result.map_err(run_err)
}

/// Saves a database connection (PostgreSQL, MySQL/MariaDB, SQL Server) and imports its query's result.
/// The password goes to the OS credential store, tied to the server it was
/// entered for; the project keeps the address (no password) and the query.
#[tauri::command]
pub async fn save_db_connector(state: State<'_, AppState>, mut connector: SavedConnector, password: Option<String>) -> CmdResult<TableInfo> {
    if connector.id.trim().is_empty() || connector.id.len() > 80 { return Err("연결 ID가 올바르지 않습니다".into()); }
    if connector.name.trim().is_empty() || connector.name.len() > 120 { return Err("연결 이름은 1~120자여야 합니다".into()); }
    if !cellx_core::data::is_valid_table_name(&connector.table_name) { return Err("테이블 이름이 올바르지 않습니다".into()); }
    let (_, origin) = refresh::db_source(&connector).map_err(run_err)?;
    cellx_connect::check_read_query(connector.query.as_deref().unwrap_or("")).map_err(|e| e.to_string())?;
    if connector.credential_ref.as_deref().unwrap_or("").is_empty() {
        connector.credential_ref = Some(format!("db-{}", connector.id));
    }
    if let Some(secret) = password.filter(|value| !value.is_empty()) {
        credentials::store_secret(connector.credential_ref.as_deref().unwrap(), &origin, &secret).map_err(run_err)?;
    }
    let temp = fetch_remote_to_temp(&connector).await?;
    let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    let table = refresh::import_new_remote(&mut book.wb, &mut connector, &temp).map_err(run_err)?;
    if let Some(existing) = book.connectors.iter_mut().find(|item| item.id == connector.id) { *existing = connector; }
    else { book.connectors.push(connector); }
    book.connectors.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    book.dirty = true;
    book.edits = book.edits.saturating_add(1);
    Ok(table)
}
