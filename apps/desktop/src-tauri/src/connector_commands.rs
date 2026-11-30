//! Tauri commands for reusable, local-only file connectors.
use std::io::Read;
use std::path::Path;

use cellx_core::data::TableInfo;
use cellx_core::project::SavedConnector;
use sha2::{Digest, Sha256};
use tauri::State;

use crate::commands::AppState;

type CmdResult<T> = Result<T, String>;

/// Content-based fingerprint. Size/mtime alone misses same-size replacements and
/// files whose timestamps are preserved by copy/sync tools.
fn file_fingerprint(path: &Path) -> CmdResult<String> {
    let mut file = std::fs::File::open(path)
        .map_err(|e| format!("로컬 파일을 열 수 없습니다: {e}"))?;
    let before = file.metadata()
        .map_err(|e| format!("로컬 파일 정보를 읽을 수 없습니다: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 1024 * 1024];
    loop {
        let read = file.read(&mut buffer)
            .map_err(|e| format!("로컬 파일을 읽을 수 없습니다: {e}"))?;
        if read == 0 { break; }
        hasher.update(&buffer[..read]);
    }

    // Refuse a digest if the source changed while it was being read.
    let after = file.metadata()
        .map_err(|e| format!("로컬 파일 정보를 다시 읽을 수 없습니다: {e}"))?;
    if before.len() != after.len() || before.modified().ok() != after.modified().ok() {
        return Err("파일을 읽는 동안 원본 파일이 변경되었습니다. 다시 시도해 주세요.".into());
    }

    let digest = hasher.finalize().iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    // The digest, not metadata, defines content identity. Legacy size:mtime
    // fingerprints safely appear changed and are refreshed once.
    Ok(format!("sha256:{}:{digest}", before.len()))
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
    connector.schema = source_schema(&mut book.wb, &connector)?;
    let table = import_source(&mut book.wb, &connector)?;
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
        let temp = fetch_remote_to_temp(&saved_connector).await?;
        let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
        let mut connector = book.connectors.iter().find(|item| item.id == id)
            .ok_or_else(|| "저장된 데이터 연결을 찾을 수 없습니다".to_string())?.clone();
        let current_schema = book.wb.data().inspect_file_schema(&temp, &connector.locale)
            .map_err(crate::commands::err)?
            .into_iter().map(|column| (column.name, column.sql_type)).collect::<Vec<_>>();
        if !connector.schema.is_empty() && connector.schema != current_schema && !accept_schema_change {
            let _ = std::fs::remove_file(&temp);
            return Err(format!(
                "SCHEMA_DRIFT: API 응답의 열 구조가 변경되었습니다. 기존 {}개 열, 현재 {}개 열입니다. 구조 변경을 수락하고 새로 고치시겠습니까?",
                connector.schema.len(), current_schema.len()
            ));
        }
        let imported = book.wb.import_data_with_locale(&temp, &connector.table_name, &connector.locale)
            .map_err(crate::commands::err);
        let _ = std::fs::remove_file(&temp);
        let table = imported?;
        connector.schema = current_schema;
        connector.fingerprint = format!("remote:{}", connector.source_type);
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
    let current_schema = source_schema(&mut book.wb, &connector)?;
    if !connector.schema.is_empty() && connector.schema != current_schema && !accept_schema_change {
        return Err(format!(
            "SCHEMA_DRIFT: 원본 파일의 열 구조가 변경되었습니다. 기존 {}개 열, 현재 {}개 열입니다. 구조 변경을 수락하고 새로 고치시겠습니까?",
            connector.schema.len(), current_schema.len()
        ));
    }
    let table = import_source(&mut book.wb, &connector)?;
    connector.schema = current_schema;
    connector.fingerprint = fingerprint;
    if let Some(saved) = book.connectors.iter_mut().find(|item| item.id == connector.id) {
        *saved = connector;
    }
    book.dirty = true;
    book.edits = book.edits.saturating_add(1);
    Ok(table)
}

/// The query of an incremental refresh: the connector's query, keeping only
/// the rows whose key is larger than `after` (an SQL literal).
fn incremental_query(kind: &str, query: &str, key: &str, after: &str) -> String {
    let column = match kind {
        "mysql" => format!("`{}`", key.replace('`', "``")),
        "sqlserver" => format!("[{}]", key.replace(']', "]]")),
        _ => format!("\"{}\"", key.replace('"', "\"\"")),
    };
    let query = query.trim().trim_end_matches(|c: char| c == ';' || c.is_whitespace());
    // The query on lines of its own, so a trailing `--` comment ends before `)`.
    format!("SELECT * FROM (\n{query}\n) AS cellx_incremental WHERE {column} > {after}")
}

/// Refreshes a database connection that has a key column by fetching only
/// the rows past the largest key already in its data sheet and adding them.
/// `None`: not such a connection, or nothing imported yet (refresh it all).
async fn refresh_db_incrementally(state: &State<'_, AppState>, connector: &SavedConnector) -> CmdResult<Option<TableInfo>> {
    let kind = connector.source_type.as_str();
    let Some(key) = connector.incremental_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) else { return Ok(None) };
    if !matches!(kind, "postgres" | "mysql" | "sqlserver") {
        return Ok(None);
    }
    let after = {
        let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
        if !book.wb.data().has_table(&connector.table_name) {
            return Ok(None);
        }
        book.wb.data().max_literal(&connector.table_name, key).map_err(crate::commands::err)?
    };
    let Some(after) = after else { return Ok(None) };
    let mut delta = connector.clone();
    delta.query = Some(incremental_query(kind, connector.query.as_deref().unwrap_or(""), key, &after));
    let temp = fetch_remote_to_temp(&delta).await?;
    // Only a header: nothing new.
    let rows = std::fs::read_to_string(&temp).map(|text| text.lines().skip(1).any(|l| !l.is_empty())).unwrap_or(true);
    let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    let result = if !rows {
        book.wb.data().table_info(&connector.table_name).map_err(crate::commands::err)
    } else {
        // Column names must match; their types are guessed from few rows here.
        let names: Vec<String> = book.wb.data().inspect_file_schema(&temp, &connector.locale)
            .map_err(crate::commands::err)?
            .into_iter().map(|column| column.name).collect();
        let saved: Vec<String> = connector.schema.iter().map(|(name, _)| name.clone()).collect();
        if !saved.is_empty() && names != saved {
            let _ = std::fs::remove_file(&temp);
            return Err(format!(
                "SCHEMA_DRIFT: 쿼리 결과의 열 구조가 변경되었습니다. 기존 {}개 열, 현재 {}개 열입니다. 구조 변경을 수락하고 전체를 다시 가져오시겠습니까?",
                saved.len(), names.len()
            ));
        }
        book.wb.append_data_with_locale(&temp, &connector.table_name, &connector.locale).map_err(crate::commands::err)
    };
    let _ = std::fs::remove_file(&temp);
    let table = result?;
    book.dirty = true;
    book.edits = book.edits.saturating_add(1);
    Ok(Some(table))
}

/// Column names and types the source imports as: from DuckDB's readers for
/// CSV, TSV and Parquet, from the cells for xlsx, xlsm, xlsb, xls and ods.
fn source_schema(wb: &mut cellx_core::Workbook, connector: &SavedConnector) -> CmdResult<Vec<(String, String)>> {
    let path = Path::new(&connector.path);
    let schema = if cellx_core::data::is_spreadsheet(path) {
        cellx_core::data::spreadsheet_schema(path, connector.sheet.as_deref(), connector.header)
    } else {
        wb.data().inspect_file_schema(path, &connector.locale)
    }
    .map_err(crate::commands::err)?;
    Ok(schema.into_iter().map(|column| (column.name, column.sql_type)).collect())
}

fn import_source(wb: &mut cellx_core::Workbook, connector: &SavedConnector) -> CmdResult<TableInfo> {
    let path = Path::new(&connector.path);
    if cellx_core::data::is_spreadsheet(path) {
        wb.import_spreadsheet_data(path, &connector.table_name, connector.sheet.as_deref(), connector.header)
    } else {
        wb.import_data_with_locale(path, &connector.table_name, &connector.locale)
    }
    .map_err(crate::commands::err)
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
    if let Some(key) = secret_key { let _ = delete_credential(&key); }
    if before != book.connectors.len() {
        // Removing a connector does not delete the imported data sheet.
        book.dirty = true;
        book.edits = book.edits.saturating_add(1);
    }
    Ok(book.connectors.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_detects_same_size_content_replacement() {
        let path = std::env::temp_dir().join(format!("cellx-fingerprint-{}.csv", std::process::id()));
        std::fs::write(&path, b"alpha,1\n").unwrap();
        let first = file_fingerprint(&path).unwrap();
        std::fs::write(&path, b"bravo,2\n").unwrap();
        let second = file_fingerprint(&path).unwrap();
        assert_ne!(first, second, "same-size source replacement must be detected");
        assert!(second.starts_with("sha256:"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn fingerprint_is_stable_for_unchanged_content() {
        let path = std::env::temp_dir().join(format!("cellx-fingerprint-stable-{}.csv", std::process::id()));
        std::fs::write(&path, b"alpha,1\n").unwrap();
        let first = file_fingerprint(&path).unwrap();
        let second = file_fingerprint(&path).unwrap();
        assert_eq!(first, second);
        let _ = std::fs::remove_file(path);
    }
}


// REST API connector. Secrets are held in the operating-system credential store.
const CREDENTIAL_SERVICE: &str = "com.cellx.desktop.remote-connector";
const MAX_API_RESPONSE_BYTES: usize = 50 * 1024 * 1024;
const MAX_API_ROWS: usize = 250_000;
static API_TEMP_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn credential_entry(key: &str) -> CmdResult<keyring::Entry> {
    keyring::Entry::new(CREDENTIAL_SERVICE, key)
        .map_err(|e| format!("OS 자격증명 저장소를 사용할 수 없습니다: {e}"))
}
fn credential_exists(key: &str) -> bool {
    credential_entry(key).and_then(|entry| entry.get_password()
        .map_err(|e| format!("자격증명을 읽을 수 없습니다: {e}"))).is_ok()
}
/// The scheme, host and port a token was entered for. The token is sent only
/// there: a project file names the URL, so a changed or shared project must not
/// be able to send a saved token somewhere else.
fn url_origin(url: &reqwest::Url) -> String {
    url.origin().ascii_serialization()
}

/// A token may travel over plain HTTP only to this machine.
fn may_carry_token(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        || matches!(url.host_str(), Some("localhost") | Some("127.0.0.1") | Some("[::1]") | Some("::1"))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredToken {
    origin: String,
    token: String,
}

fn store_token(key: &str, url: &reqwest::Url, token: &str) -> CmdResult<()> {
    store_secret(key, &url_origin(url), token)
}

/// Keeps `secret` in the OS credential store under `key`, tied to `origin`:
/// [`secret_for`] gives it back only for that same origin.
fn store_secret(key: &str, origin: &str, secret: &str) -> CmdResult<()> {
    let stored = serde_json::to_string(&StoredToken { origin: origin.to_string(), token: secret.to_string() })
        .map_err(|e| e.to_string())?;
    credential_entry(key)?.set_password(&stored)
        .map_err(|e| format!("OS 자격증명 저장소에 토큰을 저장하지 못했습니다: {e}"))
}

fn connector_secret(connector: &SavedConnector, url: &reqwest::Url) -> CmdResult<Option<String>> {
    secret_for(connector, &url_origin(url))
}

fn secret_for(connector: &SavedConnector, origin: &str) -> CmdResult<Option<String>> {
    let Some(key) = connector.credential_ref.as_deref() else { return Ok(None); };
    let stored = match credential_entry(key)?.get_password() {
        Ok(value) => value,
        Err(keyring::Error::NoEntry) => return Ok(None),
        Err(e) => return Err(format!("OS 자격증명을 읽을 수 없습니다: {e}")),
    };
    let stored: StoredToken = serde_json::from_str(&stored)
        .map_err(|_| "저장된 토큰 형식이 올바르지 않습니다. 연결을 다시 만들고 토큰을 입력하세요.".to_string())?;
    if stored.origin != origin {
        return Err(format!(
            "저장된 자격 증명은 {}용입니다. 다른 주소({origin})로는 보내지 않습니다. 이 주소가 맞다면 연결을 다시 만들고 다시 입력하세요.",
            stored.origin
        ));
    }
    Ok(Some(stored.token))
}
fn delete_credential(key: &str) -> CmdResult<()> {
    match credential_entry(key)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("OS 자격증명을 삭제하지 못했습니다: {e}")),
    }
}
fn api_rows(payload: serde_json::Value, path: &str) -> CmdResult<Vec<serde_json::Map<String, serde_json::Value>>> {
    let mut value = &payload;
    if !path.trim().is_empty() {
        for segment in path.split('.').filter(|part| !part.is_empty()) {
            value = value.get(segment).ok_or_else(|| format!("JSON 경로 '{path}'를 찾을 수 없습니다"))?;
        }
    } else if !value.is_array() {
        value = value.get("data").or_else(|| value.get("results")).or_else(|| value.get("items"))
            .ok_or_else(|| "응답이 배열이 아닙니다. JSON 배열 경로를 지정해 주세요.".to_string())?;
    }
    let rows = value.as_array().ok_or_else(|| "지정한 JSON 경로의 값이 배열이 아닙니다".to_string())?;
    if rows.len() > MAX_API_ROWS { return Err(format!("API 응답 행이 제한({MAX_API_ROWS})을 초과했습니다")); }
    rows.iter().enumerate().map(|(index, row)| {
        row.as_object().cloned().ok_or_else(|| format!("API 응답의 {}번째 행이 JSON 객체가 아닙니다", index + 1))
    }).collect()
}
fn json_cell(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(value) => value.clone(),
        serde_json::Value::Number(value) => value.to_string(),
        serde_json::Value::Bool(value) => value.to_string(),
        other => other.to_string(),
    }
}
fn api_next_url(
    payload: &serde_json::Value,
    link_header: Option<&str>,
    current: &reqwest::Url,
) -> CmdResult<Option<reqwest::Url>> {
    // RFC 8288 Link headers take precedence over vendor-specific JSON envelopes.
    let candidate = link_header.and_then(|header| {
        header.split(',').find_map(|part| {
            let (target, params) = part.trim().split_once(';')?;
            let is_next = params.split(';').any(|param| {
                param.trim().trim_matches('"').eq_ignore_ascii_case("rel=next")
                    || param.trim().eq_ignore_ascii_case("rel=\"next\"")
            });
            if !is_next { return None; }
            target.trim().strip_prefix('<')?.strip_suffix('>').map(str::to_owned)
        })
    }).or_else(|| {
        let candidates = [
            payload.pointer("/next"),
            payload.pointer("/next_url"),
            payload.pointer("/links/next"),
            payload.pointer("/pagination/next"),
            payload.pointer("/meta/next"),
        ];
        candidates.into_iter().flatten().find_map(|value| {
            if let Some(url) = value.as_str() {
                Some(url.to_owned())
            } else {
                value.get("href").or_else(|| value.get("url"))
                    .and_then(serde_json::Value::as_str).map(str::to_owned)
            }
        })
    });

    let Some(candidate) = candidate.filter(|value| !value.trim().is_empty()) else {
        return Ok(None);
    };
    // A cursor token is not a URL. Only follow values that are clearly URL references.
    let candidate = candidate.trim();
    if !(candidate.contains("://") || candidate.starts_with('/') || candidate.starts_with('?')
        || candidate.starts_with("./") || candidate.starts_with("../")) {
        return Ok(None);
    }
    let next = current.join(candidate)
        .map_err(|e| format!("API 다음 페이지 주소가 올바르지 않습니다: {e}"))?;
    if !matches!(next.scheme(), "http" | "https") || !next.username().is_empty() || next.password().is_some() {
        return Err("API 다음 페이지 주소는 사용자 정보가 없는 HTTP 또는 HTTPS URL이어야 합니다".into());
    }
    Ok(Some(next))
}

async fn fetch_api_to_temp(connector: &SavedConnector) -> CmdResult<std::path::PathBuf> {
    const MAX_API_PAGES: usize = 100;
    let parsed = reqwest::Url::parse(&connector.path).map_err(|e| format!("API URL이 올바르지 않습니다: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("API 주소는 사용자 정보가 포함되지 않은 HTTP 또는 HTTPS URL이어야 합니다".into());
    }
    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::limited(5)).build()
        .map_err(|e| format!("HTTP 클라이언트를 만들 수 없습니다: {e}"))?;
    let token = connector_secret(connector, &parsed)?.filter(|token| !token.trim().is_empty());
    if token.is_some() && !may_carry_token(&parsed) {
        return Err("토큰은 HTTPS 주소로만 보냅니다 (이 PC의 localhost는 예외)".into());
    }

    let initial_origin = url_origin(&parsed);
    let mut next_url = Some(parsed);
    let mut visited = std::collections::HashSet::<String>::new();
    let mut total_bytes = 0usize;
    let mut rows = Vec::new();

    for page in 0..MAX_API_PAGES {
        let url = next_url.take().ok_or_else(|| "API 페이지 주소가 누락되었습니다".to_string())?;
        if !visited.insert(url.as_str().to_owned()) {
            return Err("API 페이지 연결에서 순환 참조가 감지되었습니다".into());
        }
        // A next-page link may point at another host. Never forward a saved bearer
        // token to a different origin, even when the endpoint advertises that URL.
        if token.is_some() && url_origin(&url) != initial_origin {
            return Err("API 다음 페이지가 다른 출처를 가리킵니다. 보안을 위해 Bearer 토큰을 전달하지 않았습니다.".into());
        }
        if token.is_some() && !may_carry_token(&url) {
            return Err("토큰은 HTTPS 주소로만 보냅니다 (이 PC의 localhost는 예외)".into());
        }

        let mut request = client.get(url.clone());
        if let Some(secret) = token.as_deref() {
            request = request.bearer_auth(secret);
        }
        let mut response = request.send().await.map_err(|e| format!("API 요청에 실패했습니다: {e}"))?;
        if !response.status().is_success() {
            return Err(format!("API 응답 오류: HTTP {}", response.status()));
        }
        if response.content_length().is_some_and(|size| total_bytes.saturating_add(size as usize) > MAX_API_RESPONSE_BYTES) {
            return Err("API 전체 페이지 응답이 50MB 제한을 초과했습니다".into());
        }
        let link_header = response.headers().get(reqwest::header::LINK)
            .and_then(|value| value.to_str().ok()).map(str::to_owned);
        // Read in chunks so responses without Content-Length cannot exceed the
        // aggregate 50 MiB limit while being buffered.
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| format!("API 응답을 읽지 못했습니다: {e}"))? {
            if total_bytes.saturating_add(body.len()).saturating_add(chunk.len()) > MAX_API_RESPONSE_BYTES {
                return Err("API 전체 페이지 응답이 50MB 제한을 초과했습니다".into());
            }
            body.extend_from_slice(&chunk);
        }
        total_bytes = total_bytes.saturating_add(body.len());
        let payload: serde_json::Value = serde_json::from_slice(&body)
            .map_err(|e| format!("API 응답이 유효한 JSON이 아닙니다: {e}"))?;
        rows.extend(api_rows(payload.clone(), connector.query.as_deref().unwrap_or(""))?);
        if rows.len() > MAX_API_ROWS {
            return Err(format!("API 전체 페이지 행이 제한({MAX_API_ROWS})을 초과했습니다"));
        }

        next_url = api_next_url(&payload, link_header.as_deref(), &url)?;
        if next_url.is_none() { break; }
        if page + 1 == MAX_API_PAGES {
            return Err(format!("API 페이지 수가 제한({MAX_API_PAGES})을 초과했습니다"));
        }
    }

    if rows.is_empty() { return Err("API 응답에 가져올 행이 없습니다".into()); }
    let mut columns = Vec::<String>::new();
    for row in &rows {
        for key in row.keys() {
            if !columns.iter().any(|column| column == key) { columns.push(key.clone()); }
        }
    }
    if columns.is_empty() { return Err("API 응답에 열이 없습니다".into()); }
    let id = API_TEMP_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("cellx-api-{}-{id}.csv", std::process::id()));
    let write_result = (|| -> CmdResult<()> {
        let mut writer = csv::Writer::from_path(&path).map_err(|e| format!("API 임시 파일을 만들 수 없습니다: {e}"))?;
        writer.write_record(&columns).map_err(|e| format!("API 열 이름을 기록하지 못했습니다: {e}"))?;
        for row in &rows {
            let values = columns.iter().map(|column| row.get(column).map(json_cell).unwrap_or_default());
            writer.write_record(values).map_err(|e| format!("API 데이터를 기록하지 못했습니다: {e}"))?;
        }
        writer.flush().map_err(|e| format!("API 임시 파일을 저장하지 못했습니다: {e}"))?;
        Ok(())
    })();
    if let Err(error) = write_result { let _ = std::fs::remove_file(&path); return Err(error); }
    Ok(path)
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
        if !may_carry_token(&url) {
            return Err("토큰은 HTTPS 주소로만 보냅니다 (이 PC의 localhost는 예외)".into());
        }
        store_token(connector.credential_ref.as_deref().unwrap(), &url, &secret)?;
    }
    let temp = fetch_api_to_temp(&connector).await?;
    let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    let imported = book.wb.import_data_with_locale(&temp, &connector.table_name, &connector.locale)
        .map_err(crate::commands::err);
    let _ = std::fs::remove_file(&temp);
    let table = imported?;
    connector.schema = table.columns.iter().map(|column| (column.name.clone(), column.sql_type.clone())).collect();
    connector.fingerprint = "remote:rest_api".into();
    if let Some(existing) = book.connectors.iter_mut().find(|item| item.id == connector.id) { *existing = connector; }
    else { book.connectors.push(connector); }
    book.connectors.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    book.dirty = true;
    book.edits = book.edits.saturating_add(1);
    Ok(table)
}

/// Fetches a remote connector's data into a temporary CSV for import.
async fn fetch_remote_to_temp(connector: &SavedConnector) -> CmdResult<std::path::PathBuf> {
    match connector.source_type.as_str() {
        "rest_api" => fetch_api_to_temp(connector).await,
        "postgres" | "mysql" | "sqlserver" => fetch_db_to_temp(connector).await,
        other => Err(format!("지원하지 않는 연결 종류입니다: {other}")),
    }
}

/// The address of a database connector, and the origin its password is tied to.
fn db_source(connector: &SavedConnector) -> CmdResult<(cellx_connect::SqlSource, String)> {
    let kind = connector.source_type.as_str();
    let source = match kind {
        "postgres" => cellx_connect::postgres::parse(&connector.path),
        "mysql" => cellx_connect::mysql::parse(&connector.path),
        "sqlserver" => cellx_connect::sqlserver::parse(&connector.path),
        other => return Err(format!("지원하지 않는 데이터베이스입니다: {other}")),
    }
    .map_err(|e| e.to_string())?;
    let origin = source.origin(kind);
    Ok((source, origin))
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

async fn fetch_db_to_temp(connector: &SavedConnector) -> CmdResult<std::path::PathBuf> {
    let cancel = cellx_connect::Cancel::new();
    if let Ok(mut running) = RUNNING_FETCHES.lock() {
        running.insert(connector.id.clone(), cancel.clone());
    }
    let result = fetch_db(connector, &cancel).await;
    if let Ok(mut running) = RUNNING_FETCHES.lock() {
        running.remove(&connector.id);
    }
    result
}

async fn fetch_db(connector: &SavedConnector, cancel: &cellx_connect::Cancel) -> CmdResult<std::path::PathBuf> {
    let (source, origin) = db_source(connector)?;
    let password = secret_for(connector, &origin)?;
    let query = connector.query.as_deref().unwrap_or("");
    let id = API_TEMP_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("cellx-db-{}-{id}.csv", std::process::id()));
    let limits = cellx_connect::Limits::default();
    match connector.source_type.as_str() {
        "mysql" => cellx_connect::mysql::query_to_csv(&source, password.as_deref(), query, &path, limits, cancel).await,
        "sqlserver" => cellx_connect::sqlserver::query_to_csv(&source, password.as_deref(), query, &path, limits, cancel).await,
        _ => cellx_connect::postgres::query_to_csv(&source, password.as_deref(), query, &path, limits, cancel).await,
    }
    .map_err(|e| e.to_string())?;
    Ok(path)
}

/// Saves a database connection (PostgreSQL, MySQL/MariaDB, SQL Server) and imports its query's result.
/// The password goes to the OS credential store, tied to the server it was
/// entered for; the project keeps the address (no password) and the query.
#[tauri::command]
pub async fn save_db_connector(state: State<'_, AppState>, mut connector: SavedConnector, password: Option<String>) -> CmdResult<TableInfo> {
    if connector.id.trim().is_empty() || connector.id.len() > 80 { return Err("연결 ID가 올바르지 않습니다".into()); }
    if connector.name.trim().is_empty() || connector.name.len() > 120 { return Err("연결 이름은 1~120자여야 합니다".into()); }
    if !cellx_core::data::is_valid_table_name(&connector.table_name) { return Err("테이블 이름이 올바르지 않습니다".into()); }
    let (_, origin) = db_source(&connector)?;
    cellx_connect::check_read_query(connector.query.as_deref().unwrap_or("")).map_err(|e| e.to_string())?;
    if connector.credential_ref.as_deref().unwrap_or("").is_empty() {
        connector.credential_ref = Some(format!("db-{}", connector.id));
    }
    if let Some(secret) = password.filter(|value| !value.is_empty()) {
        store_secret(connector.credential_ref.as_deref().unwrap(), &origin, &secret)?;
    }
    let temp = fetch_remote_to_temp(&connector).await?;
    let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    let imported = book.wb.import_data_with_locale(&temp, &connector.table_name, &connector.locale)
        .map_err(crate::commands::err);
    let _ = std::fs::remove_file(&temp);
    let table = imported?;
    connector.schema = table.columns.iter().map(|column| (column.name.clone(), column.sql_type.clone())).collect();
    connector.fingerprint = format!("remote:{}", connector.source_type);
    if let Some(existing) = book.connectors.iter_mut().find(|item| item.id == connector.id) { *existing = connector; }
    else { book.connectors.push(connector); }
    book.connectors.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    book.dirty = true;
    book.edits = book.edits.saturating_add(1);
    Ok(table)
}

#[cfg(test)]
mod remote_api_tests {
    use super::*;

    #[test]
    fn incremental_queries_wrap_the_saved_query() {
        assert_eq!(
            incremental_query("postgres", "SELECT * FROM orders -- all\n;", "id", "41"),
            "SELECT * FROM (\nSELECT * FROM orders -- all\n) AS cellx_incremental WHERE \"id\" > 41"
        );
        assert_eq!(
            incremental_query("mysql", "SELECT * FROM t", "updated at", "'2024-01-02 09:30:00'"),
            "SELECT * FROM (\nSELECT * FROM t\n) AS cellx_incremental WHERE `updated at` > '2024-01-02 09:30:00'"
        );
        assert!(incremental_query("sqlserver", "SELECT 1 AS [a]]b]", "a]b", "1").ends_with("WHERE [a]]b] > 1"));
    }

    #[test]
    fn extracts_records_from_nested_json_path() {
        let payload = serde_json::json!({
            "data": { "items": [
                { "id": 1, "name": "alpha" },
                { "id": 2, "name": "beta" }
            ]}
        });
        let rows = api_rows(payload, "data.items").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get("name").and_then(|v| v.as_str()), Some("alpha"));
    }

    #[test]
    fn accepts_top_level_array_without_path() {
        let payload = serde_json::json!([{ "value": 10 }]);
        let rows = api_rows(payload, "").unwrap();
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn rejects_missing_or_non_array_json_path() {
        let payload = serde_json::json!({ "data": { "item": { "id": 1 } } });
        assert!(api_rows(payload.clone(), "missing").is_err());
        assert!(api_rows(payload, "data.item").is_err());
    }

    #[test]
    fn tokens_go_only_to_https_or_this_machine() {
        let url = |s: &str| reqwest::Url::parse(s).unwrap();
        assert!(may_carry_token(&url("https://api.example.com/v1")));
        assert!(may_carry_token(&url("http://localhost:8080/x")));
        assert!(may_carry_token(&url("http://127.0.0.1/x")));
        assert!(!may_carry_token(&url("http://api.example.com/v1")));
        assert_eq!(url_origin(&url("https://api.example.com/v1/items?x=1")), "https://api.example.com");
        assert_ne!(url_origin(&url("https://api.example.com/")), url_origin(&url("https://api.example.com.evil.test/")));
        assert_ne!(url_origin(&url("https://api.example.com/")), url_origin(&url("https://api.example.com:8443/")));
    }

    #[test]
    fn serializes_nested_values_as_json_text() {
        let value = serde_json::json!({ "nested": [1, 2, 3] });
        assert_eq!(json_cell(&value), r#"{"nested":[1,2,3]}"#);
    }
}


#[cfg(test)]
mod pagination_tests {
    use super::*;

    #[test]
    fn follows_absolute_and_relative_json_next_links() {
        let current = reqwest::Url::parse("https://api.example.com/v1/items?page=1").unwrap();
        let payload = serde_json::json!({"next": "/v1/items?page=2"});
        let next = api_next_url(&payload, None, &current).unwrap().unwrap();
        assert_eq!(next.as_str(), "https://api.example.com/v1/items?page=2");

        let payload = serde_json::json!({"links": {"next": {"href": "https://api.example.com/v1/items?page=3"}}});
        let next = api_next_url(&payload, None, &current).unwrap().unwrap();
        assert_eq!(next.as_str(), "https://api.example.com/v1/items?page=3");
    }

    #[test]
    fn prefers_rfc_link_header_and_stops_without_next_url() {
        let current = reqwest::Url::parse("https://api.example.com/items?page=1").unwrap();
        let payload = serde_json::json!({"next": "/json-next"});
        let next = api_next_url(&payload, Some("</items?page=2>; rel=\"next\", </items?page=9>; rel=\"last\""), &current)
            .unwrap().unwrap();
        assert_eq!(next.as_str(), "https://api.example.com/items?page=2");

        let payload = serde_json::json!({"next": null, "data": []});
        assert!(api_next_url(&payload, None, &current).unwrap().is_none());
    }

    #[test]
    fn ignores_opaque_cursors_and_rejects_unsafe_next_urls() {
        let current = reqwest::Url::parse("https://api.example.com/items").unwrap();
        let payload = serde_json::json!({"next": "eyJjdXJzb3IiOiIxMjMifQ=="});
        assert!(api_next_url(&payload, None, &current).unwrap().is_none());

        let payload = serde_json::json!({"next": "file:///etc/passwd"});
        assert!(api_next_url(&payload, None, &current).is_err());

        let payload = serde_json::json!({"next": "https://user:pass@example.com/items"});
        assert!(api_next_url(&payload, None, &current).is_err());
    }
}
