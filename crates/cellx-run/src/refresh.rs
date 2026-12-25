//! Refreshing saved data connections into a workbook: local files, REST APIs
//! and databases, a database's incremental refresh, and the column-layout
//! check (`SCHEMA_DRIFT`).
//!
//! Fetching over the network does not touch the workbook, so the app can
//! fetch without holding its workbook lock and then apply the result:
//! [`fetch_remote_to_temp`] (or [`incremental_fetch`]) first, then
//! [`apply_remote`] (or [`apply_incremental`]). A run that owns its workbook
//! calls [`refresh_connector`], which does both.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;
#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};

use cellx_core::data::{CombineSource, TableInfo};
use cellx_core::folder::FolderFile;
use cellx_core::project::SavedConnector;
use cellx_core::sealed::{TempSink, TempText};
use cellx_core::Workbook;
use sha2::{Digest, Sha256};

pub use crate::rest::{may_carry_token, url_origin};
use crate::{failed, Credentials, RefreshError, Result};

/// Numbers temporary files, so two fetches never share one.
#[cfg(test)]
static TEMP_ID: AtomicU64 = AtomicU64::new(1);

/// The connection kinds that run SQL on a database server.
pub fn is_database(source_type: &str) -> bool {
    matches!(source_type, "postgres" | "mysql" | "sqlserver")
}

/// The connection kinds that read this computer's files.
pub fn is_local(source_type: &str) -> bool {
    matches!(source_type, "local_file" | "local_folder")
}

/// The fingerprint of a local connection's source: the file's, or of a folder
/// the names and contents of the files matching its pattern, so that a new,
/// changed or removed file changes it.
pub fn source_fingerprint(connector: &SavedConnector) -> Result<String> {
    if connector.source_type != "local_folder" {
        return file_fingerprint(Path::new(&connector.path));
    }
    let files = folder_files(connector)?;
    let mut hasher = Sha256::new();
    for file in &files {
        hasher.update(file.name.as_bytes());
        hasher.update([0]);
        hasher.update(file_fingerprint(&file.path)?.as_bytes());
        hasher.update([0]);
    }
    let digest = hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    Ok(format!("folder:{}:{digest}", files.len()))
}

/// The files a folder connection reads now, ordered by name.
pub fn folder_files(connector: &SavedConnector) -> Result<Vec<FolderFile>> {
    let pattern = connector.pattern.as_deref().unwrap_or("*");
    Ok(cellx_core::folder::folder_files(Path::new(&connector.path), pattern, connector.recursive)?)
}

/// Imports every matching file of a folder connection into its data sheet,
/// unless the columns differ from the saved layout (see
/// [`cellx_core::folder::same_layout`]) and the change was not accepted.
fn refresh_folder(wb: &mut Workbook, connector: &mut SavedConnector, fingerprint: String, accept_schema_change: bool) -> Result<TableInfo> {
    let sources: Vec<CombineSource> = folder_files(connector)?
        .into_iter()
        .map(|file| CombineSource {
            path: file.path.to_string_lossy().into_owned(),
            label: Some(file.name),
            encoding: connector.encoding.clone(),
            sheet: connector.sheet.clone(),
            header: connector.header,
        })
        .collect();
    let saved = connector.schema.clone();
    let (table, schema) = wb.import_checked_combined_data(&sources, &connector.table_name, &connector.locale, &|now| {
        accept_schema_change || saved.is_empty() || cellx_core::folder::same_layout(&saved, now)
    })?;
    let Some(table) = table else {
        return Err(RefreshError::SchemaDrift(format!(
            "SCHEMA_DRIFT: 폴더 파일들의 열 구조가 변경되었습니다. 기존 {}개 열, 현재 {}개 열입니다. 구조 변경을 수락하고 새로 고치시겠습니까?",
            saved.len(), schema.len()
        )));
    };
    connector.schema = schema;
    connector.fingerprint = fingerprint;
    Ok(table)
}

/// Content-based fingerprint. Size/mtime alone misses same-size replacements and
/// files whose timestamps are preserved by copy/sync tools.
pub fn file_fingerprint(path: &Path) -> Result<String> {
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

/// Column names and types the source imports as: from DuckDB's readers for
/// CSV, TSV and Parquet, from the cells for xlsx, xlsm, xlsb, xls and ods.
pub fn source_schema(wb: &mut Workbook, connector: &SavedConnector) -> Result<Vec<(String, String)>> {
    let path = Path::new(&connector.path);
    let schema = if cellx_core::data::is_spreadsheet(path) {
        cellx_core::data::spreadsheet_schema(path, connector.sheet.as_deref(), connector.header)
    } else {
        wb.data().inspect_file_schema(path, &connector.locale)
    }?;
    Ok(schema.into_iter().map(|column| (column.name, column.sql_type)).collect())
}

/// Imports a local file connection's source into its data sheet.
pub fn import_source(wb: &mut Workbook, connector: &SavedConnector) -> Result<TableInfo> {
    let path = Path::new(&connector.path);
    Ok(if cellx_core::data::is_spreadsheet(path) {
        wb.import_spreadsheet_data(path, &connector.table_name, connector.sheet.as_deref(), connector.header)
    } else {
        wb.import_data_with_locale(path, &connector.table_name, &connector.locale)
    }?)
}

/// Refreshes a local file or folder connection whose source had `fingerprint`
/// (from [`source_fingerprint`], taken before; hashing reads the whole file). On
/// success the connection keeps the new layout and fingerprint.
pub fn refresh_file(wb: &mut Workbook, connector: &mut SavedConnector, fingerprint: String, accept_schema_change: bool) -> Result<TableInfo> {
    if connector.source_type == "local_folder" {
        return refresh_folder(wb, connector, fingerprint, accept_schema_change);
    }
    let current_schema = source_schema(wb, connector)?;
    if !connector.schema.is_empty() && connector.schema != current_schema && !accept_schema_change {
        return Err(RefreshError::SchemaDrift(format!(
            "SCHEMA_DRIFT: 원본 파일의 열 구조가 변경되었습니다. 기존 {}개 열, 현재 {}개 열입니다. 구조 변경을 수락하고 새로 고치시겠습니까?",
            connector.schema.len(), current_schema.len()
        )));
    }
    let table = import_source(wb, connector)?;
    connector.schema = current_schema;
    connector.fingerprint = fingerprint;
    Ok(table)
}

/// Fetches a remote connection's data (REST API or database query) into a
/// temporary CSV for import, encrypted on disk. `cancel` stops a database query.
pub async fn fetch_remote_to_temp(connector: &SavedConnector, credentials: &Credentials, cancel: &cellx_connect::Cancel) -> Result<TempText> {
    match connector.source_type.as_str() {
        "rest_api" => crate::rest::fetch_api_to_temp(connector, credentials).await,
        "postgres" | "mysql" | "sqlserver" => fetch_db(connector, credentials, cancel).await,
        other => Err(failed(format!("지원하지 않는 연결 종류입니다: {other}"))),
    }
}

/// Replaces a remote connection's data sheet with the fetched `temp` file,
/// unless its columns differ from the saved layout and the change was not
/// accepted. `temp` is removed either way.
pub fn apply_remote(wb: &mut Workbook, connector: &mut SavedConnector, temp: &Path, accept_schema_change: bool) -> Result<TableInfo> {
    let result = replace_with(wb, connector, temp, accept_schema_change);
    let _ = std::fs::remove_file(temp);
    result
}

fn replace_with(wb: &mut Workbook, connector: &mut SavedConnector, temp: &Path, accept_schema_change: bool) -> Result<TableInfo> {
    let current_schema = wb.data().inspect_file_schema(temp, &connector.locale)?
        .into_iter().map(|column| (column.name, column.sql_type)).collect::<Vec<_>>();
    if !connector.schema.is_empty() && connector.schema != current_schema && !accept_schema_change {
        return Err(RefreshError::SchemaDrift(format!(
            "SCHEMA_DRIFT: API 응답의 열 구조가 변경되었습니다. 기존 {}개 열, 현재 {}개 열입니다. 구조 변경을 수락하고 새로 고치시겠습니까?",
            connector.schema.len(), current_schema.len()
        )));
    }
    let table = wb.import_data_with_locale(temp, &connector.table_name, &connector.locale)?;
    connector.schema = current_schema;
    connector.fingerprint = format!("remote:{}", connector.source_type);
    Ok(table)
}

/// Imports the first fetch of a new or edited remote connection: its layout
/// becomes the saved one. `temp` is removed.
pub fn import_new_remote(wb: &mut Workbook, connector: &mut SavedConnector, temp: &Path) -> Result<TableInfo> {
    let imported = wb.import_data_with_locale(temp, &connector.table_name, &connector.locale);
    let _ = std::fs::remove_file(temp);
    let table = imported?;
    connector.schema = table.columns.iter().map(|column| (column.name.clone(), column.sql_type.clone())).collect();
    connector.fingerprint = format!("remote:{}", connector.source_type);
    Ok(table)
}

/// The query of an incremental refresh: the connector's query, keeping only
/// the rows whose key is larger than `after` (an SQL literal).
pub fn incremental_query(kind: &str, query: &str, key: &str, after: &str) -> String {
    let column = match kind {
        "mysql" => format!("`{}`", key.replace('`', "``")),
        "sqlserver" => format!("[{}]", key.replace(']', "]]")),
        _ => format!("\"{}\"", key.replace('"', "\"\"")),
    };
    let query = query.trim().trim_end_matches(|c: char| c == ';' || c.is_whitespace());
    // The query on lines of its own, so a trailing `--` comment ends before `)`.
    format!("SELECT * FROM (\n{query}\n) AS cellx_incremental WHERE {column} > {after}")
}

/// For a database connection that has a key column and data already
/// imported: the same connection with a query for only the rows past the
/// largest key in its data sheet. `None`: refresh it all.
pub fn incremental_plan(wb: &mut Workbook, connector: &SavedConnector) -> Result<Option<SavedConnector>> {
    let kind = connector.source_type.as_str();
    let Some(key) = connector.incremental_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) else { return Ok(None) };
    if !is_database(kind) {
        return Ok(None);
    }
    if !wb.data().has_table(&connector.table_name) {
        return Ok(None);
    }
    let Some(after) = wb.data().max_literal(&connector.table_name, key)? else { return Ok(None) };
    let mut delta = connector.clone();
    delta.query = Some(incremental_query(kind, connector.query.as_deref().unwrap_or(""), key, &after));
    Ok(Some(delta))
}

/// Adds the rows of an incremental fetch (`temp`, from the plan's query) to
/// the connection's data sheet. The column names must match the saved
/// layout. `temp` is removed.
pub fn apply_incremental(wb: &mut Workbook, connector: &SavedConnector, temp: &Path) -> Result<TableInfo> {
    let result = append_from(wb, connector, temp);
    let _ = std::fs::remove_file(temp);
    result
}

fn append_from(wb: &mut Workbook, connector: &SavedConnector, temp: &Path) -> Result<TableInfo> {
    // Only a header: nothing new.
    let rows = cellx_core::sealed::open(temp).map(|file| BufReader::new(file).lines().skip(1).any(|l| l.map_or(true, |l| !l.is_empty()))).unwrap_or(true);
    if !rows {
        return Ok(wb.data().table_info(&connector.table_name)?);
    }
    // Column names must match; their types are guessed from few rows here.
    let names: Vec<String> = wb.data().inspect_file_schema(temp, &connector.locale)?
        .into_iter().map(|column| column.name).collect();
    let saved: Vec<String> = connector.schema.iter().map(|(name, _)| name.clone()).collect();
    if !saved.is_empty() && names != saved {
        return Err(RefreshError::SchemaDrift(format!(
            "SCHEMA_DRIFT: 쿼리 결과의 열 구조가 변경되었습니다. 기존 {}개 열, 현재 {}개 열입니다. 구조 변경을 수락하고 전체를 다시 가져오시겠습니까?",
            saved.len(), names.len()
        )));
    }
    Ok(wb.append_data_with_locale(temp, &connector.table_name, &connector.locale)?)
}

/// Refreshes one saved connection of a workbook the caller owns: an
/// incremental database refresh when possible (and no layout change was
/// accepted), otherwise everything again. On success `connector` holds the
/// new layout and fingerprint; the caller saves it with the project.
pub async fn refresh_connector(
    wb: &mut Workbook,
    connector: &mut SavedConnector,
    accept_schema_change: bool,
    credentials: &Credentials,
    cancel: &cellx_connect::Cancel,
) -> Result<TableInfo> {
    if !accept_schema_change {
        if let Some(delta) = incremental_plan(wb, connector)? {
            let temp = fetch_remote_to_temp(&delta, credentials, cancel).await?;
            return apply_incremental(wb, connector, &temp);
        }
    }
    if !is_local(&connector.source_type) {
        let temp = fetch_remote_to_temp(connector, credentials, cancel).await?;
        return apply_remote(wb, connector, &temp, accept_schema_change);
    }
    let fingerprint = source_fingerprint(connector)?;
    refresh_file(wb, connector, fingerprint, accept_schema_change)
}

/// The address of a database connector, and the origin its password is tied to.
pub fn db_source(connector: &SavedConnector) -> Result<(cellx_connect::SqlSource, String)> {
    let kind = connector.source_type.as_str();
    let source = match kind {
        "postgres" => cellx_connect::postgres::parse(&connector.path),
        "mysql" => cellx_connect::mysql::parse(&connector.path),
        "sqlserver" => cellx_connect::sqlserver::parse(&connector.path),
        other => return Err(failed(format!("지원하지 않는 데이터베이스입니다: {other}"))),
    }?;
    let origin = source.origin(kind);
    Ok((source, origin))
}

async fn fetch_db(connector: &SavedConnector, credentials: &Credentials, cancel: &cellx_connect::Cancel) -> Result<TempText> {
    let (source, origin) = db_source(connector)?;
    let password = credentials.secret_for(connector.credential_ref.as_deref(), &origin)?;
    let query = connector.query.as_deref().unwrap_or("");
    let mut sink = TempSink::new("csv")?;
    let out = cellx_connect::Output::Writer(&mut sink);
    let limits = cellx_connect::Limits::default();
    match connector.source_type.as_str() {
        "mysql" => cellx_connect::mysql::query_to_csv(&source, password.as_deref(), query, out, limits, cancel).await,
        "sqlserver" => cellx_connect::sqlserver::query_to_csv(&source, password.as_deref(), query, out, limits, cancel).await,
        _ => cellx_connect::postgres::query_to_csv(&source, password.as_deref(), query, out, limits, cancel).await,
    }?;
    Ok(sink.finish()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_path(name: &str) -> PathBuf {
        let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("cellx-run-test-{}-{id}-{name}", std::process::id()))
    }

    fn connector(id: &str, source_type: &str, path: &str) -> SavedConnector {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": id, "path": path, "table_name": format!("t_{id}"),
            "locale": "en-US", "source_type": source_type,
        }))
        .unwrap()
    }

    #[test]
    fn fingerprint_detects_same_size_content_replacement() {
        let path = temp_path("fingerprint.csv");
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
        let path = temp_path("fingerprint-stable.csv");
        std::fs::write(&path, b"alpha,1\n").unwrap();
        let first = file_fingerprint(&path).unwrap();
        let second = file_fingerprint(&path).unwrap();
        assert_eq!(first, second);
        let _ = std::fs::remove_file(path);
    }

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

    #[tokio::test(flavor = "current_thread")]
    async fn local_file_refresh_keeps_layout_and_refuses_drift() {
        let path = temp_path("source.csv");
        std::fs::write(&path, "id,name\n1,a\n2,b\n").unwrap();
        let mut wb = Workbook::new().unwrap();
        let mut c = connector("file", "local_file", path.to_str().unwrap());
        let creds = Credentials::os_store();
        let cancel = cellx_connect::Cancel::new();

        let table = refresh_connector(&mut wb, &mut c, false, &creds, &cancel).await.unwrap();
        assert_eq!(table.rows, 2);
        assert_eq!(c.schema.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["id", "name"]);
        let first = c.fingerprint.clone();
        assert!(first.starts_with("sha256:"));

        std::fs::write(&path, "id,name,extra\n1,a,x\n").unwrap();
        let drift = refresh_connector(&mut wb, &mut c, false, &creds, &cancel).await.unwrap_err();
        assert!(matches!(&drift, RefreshError::SchemaDrift(m) if m.starts_with("SCHEMA_DRIFT: 원본 파일")), "{drift:?}");
        assert_eq!(c.fingerprint, first, "a refused refresh leaves the connection as it was");
        assert_eq!(wb.data().table_info("t_file").unwrap().rows, 2, "and the data sheet");

        let table = refresh_connector(&mut wb, &mut c, true, &creds, &cancel).await.unwrap();
        assert_eq!((table.rows, table.columns.len()), (1, 3));
        assert_eq!(c.schema.len(), 3);
        assert_ne!(c.fingerprint, first);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn remote_layout_change_is_refused_and_the_temp_file_removed() {
        let mut wb = Workbook::new().unwrap();
        let mut c = connector("api", "rest_api", "https://api.example.com/x");
        let first = temp_path("first.csv");
        std::fs::write(&first, "id,name\n1,a\n").unwrap();
        import_new_remote(&mut wb, &mut c, &first).unwrap();
        assert!(!first.exists());
        assert_eq!(c.fingerprint, "remote:rest_api");

        let changed = temp_path("changed.csv");
        std::fs::write(&changed, "id\n1\n").unwrap();
        let e = apply_remote(&mut wb, &mut c, &changed, false).unwrap_err();
        assert!(matches!(&e, RefreshError::SchemaDrift(m) if m.starts_with("SCHEMA_DRIFT: API")), "{e:?}");
        assert!(!changed.exists());
        assert_eq!(c.schema.len(), 2);

        std::fs::write(&changed, "id\n1\n").unwrap();
        apply_remote(&mut wb, &mut c, &changed, true).unwrap();
        assert_eq!(c.schema.len(), 1);
    }

    #[test]
    fn incremental_apply_adds_rows_or_reports_drift() {
        let mut wb = Workbook::new().unwrap();
        let mut c = connector("db", "postgres", "postgres://app@db.example.com/sales");
        c.incremental_key = Some("id".into());
        c.query = Some("SELECT * FROM orders".into());
        assert!(incremental_plan(&mut wb, &c).unwrap().is_none(), "nothing imported yet");

        let first = temp_path("db.csv");
        std::fs::write(&first, "id,name\n1,a\n2,b\n").unwrap();
        import_new_remote(&mut wb, &mut c, &first).unwrap();
        let plan = incremental_plan(&mut wb, &c).unwrap().unwrap();
        assert_eq!(plan.query.as_deref(), Some("SELECT * FROM (\nSELECT * FROM orders\n) AS cellx_incremental WHERE \"id\" > 2"));

        let empty = temp_path("empty.csv");
        std::fs::write(&empty, "id,name\n").unwrap();
        assert_eq!(apply_incremental(&mut wb, &c, &empty).unwrap().rows, 2);
        assert!(!empty.exists());

        let more = temp_path("more.csv");
        std::fs::write(&more, "id,name\n3,c\n").unwrap();
        assert_eq!(apply_incremental(&mut wb, &c, &more).unwrap().rows, 3);

        let renamed = temp_path("renamed.csv");
        std::fs::write(&renamed, "id,title\n4,d\n").unwrap();
        assert!(matches!(apply_incremental(&mut wb, &c, &renamed), Err(RefreshError::SchemaDrift(_))));
        assert!(!renamed.exists());
    }

    /// Serves one canned HTTP response per connection on 127.0.0.1 and
    /// hands back each request's `Authorization` header.
    fn serve(responses: Vec<(&'static str, &'static str)>) -> (String, std::sync::mpsc::Receiver<Option<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://127.0.0.1:{}/items", listener.local_addr().unwrap().port());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut auth = None;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break; }
                    if let Some(value) = line.strip_prefix("authorization: ").or_else(|| line.strip_prefix("Authorization: ")) {
                        auth = Some(value.trim().to_string());
                    }
                }
                let _ = tx.send(auth);
                let _ = write!(stream, "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            }
        });
        (address, rx)
    }

    #[tokio::test(flavor = "current_thread")]
    async fn rest_refusals_are_auth_failures_and_env_tokens_are_sent() {
        let (address, auth) = serve(vec![
            ("401 Unauthorized", "{}"),
            ("403 Forbidden", "{}"),
            ("500 Internal Server Error", "{}"),
            ("200 OK", r#"[{"id":1},{"id":2}]"#),
        ]);
        let origin = address.trim_end_matches("/items").to_string();
        let mut c = connector("api", "rest_api", &address);
        c.credential_ref = Some("rest-api-api".into());
        let creds = Credentials::env_only(move |name| match name {
            "CELLX_SECRET_REST_API_API" => Some("s3cret".into()),
            "CELLX_SECRET_REST_API_API_ORIGIN" => Some(origin.clone()),
            _ => None,
        });
        let cancel = cellx_connect::Cancel::new();
        let mut wb = Workbook::new().unwrap();

        for expected in ["401 Unauthorized", "403 Forbidden"] {
            let e = refresh_connector(&mut wb, &mut c, false, &creds, &cancel).await.unwrap_err();
            assert!(matches!(&e, RefreshError::Auth(m) if m == &format!("API 응답 오류: HTTP {expected}")), "{e:?}");
            assert!(e.is_credential());
        }
        let e = refresh_connector(&mut wb, &mut c, false, &creds, &cancel).await.unwrap_err();
        assert!(matches!(&e, RefreshError::Failed(_)) && !e.is_credential(), "{e:?}");

        let table = refresh_connector(&mut wb, &mut c, false, &creds, &cancel).await.unwrap();
        assert_eq!(table.rows, 2);
        let sent: Vec<Option<String>> = auth.try_iter().collect();
        assert_eq!(sent.len(), 4);
        assert!(sent.iter().all(|a| a.as_deref() == Some("Bearer s3cret")), "{sent:?}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn env_token_for_another_origin_is_not_sent() {
        let mut c = connector("api", "rest_api", "http://127.0.0.1:9/items");
        c.credential_ref = Some("k".into());
        let creds = Credentials::env_only(|name| match name {
            "CELLX_SECRET_K" => Some("s3cret".into()),
            "CELLX_SECRET_K_ORIGIN" => Some("https://api.example.com".into()),
            _ => None,
        });
        let mut wb = Workbook::new().unwrap();
        let e = refresh_connector(&mut wb, &mut c, false, &creds, &cellx_connect::Cancel::new()).await.unwrap_err();
        assert!(matches!(&e, RefreshError::Credential(m) if m.contains("https://api.example.com용")), "{e:?}");
    }

    #[tokio::test]
    async fn folder_refresh_reads_new_files_and_refuses_drift() {
        let folder = temp_path("folder");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("m1.csv"), "item,qty\napple,1\npear,2\n").unwrap();
        std::fs::write(folder.join("skip.txt"), "other\n1\n").unwrap();
        let mut c = connector("dir", "local_folder", folder.to_str().unwrap());
        c.pattern = Some("*.csv".into());
        let mut wb = Workbook::new().unwrap();
        let cancel = cellx_connect::Cancel::new();
        let credentials = Credentials::os_store();

        let first = refresh_connector(&mut wb, &mut c, false, &credentials, &cancel).await.unwrap();
        assert_eq!(first.rows, 2);
        let fingerprint = c.fingerprint.clone();
        assert_eq!(source_fingerprint(&c).unwrap(), fingerprint);

        // A later month, with a decimal in the whole-number column.
        std::fs::write(folder.join("m2.csv"), "qty,item\n2.5,plum\n").unwrap();
        assert_ne!(source_fingerprint(&c).unwrap(), fingerprint);
        let second = refresh_connector(&mut wb, &mut c, false, &credentials, &cancel).await.unwrap();
        assert_eq!(second.rows, 3);

        std::fs::write(folder.join("m3.csv"), "item,qty,note\nfig,4,x\n").unwrap();
        let drift = refresh_connector(&mut wb, &mut c, false, &credentials, &cancel).await.unwrap_err();
        assert!(drift.to_string().contains("SCHEMA_DRIFT"), "{drift}");
        assert_eq!(wb.data().table_info("t_dir").unwrap().rows, 3);
        let accepted = refresh_connector(&mut wb, &mut c, true, &credentials, &cancel).await.unwrap();
        assert_eq!(accepted.rows, 4);
        assert!(c.schema.iter().any(|(name, _)| name == "note"));

        for name in ["m1.csv", "m2.csv", "m3.csv"] {
            std::fs::remove_file(folder.join(name)).unwrap();
        }
        assert!(refresh_connector(&mut wb, &mut c, false, &credentials, &cancel).await.is_err());
        assert_eq!(wb.data().table_info("t_dir").unwrap().rows, 4);

        // With subfolders: a file added below is picked up, named by its path.
        c.recursive = true;
        std::fs::create_dir_all(folder.join("2026/11")).unwrap();
        std::fs::write(folder.join("2026/11/s.csv"), "item,qty,note\nkiwi,1,y\n").unwrap();
        let nested = refresh_connector(&mut wb, &mut c, false, &credentials, &cancel).await.unwrap();
        assert_eq!(nested.rows, 1);
        let fingerprint = c.fingerprint.clone();
        std::fs::write(folder.join("2026/t.csv"), "item,qty,note\npear,2,z\n").unwrap();
        assert_ne!(source_fingerprint(&c).unwrap(), fingerprint);
        let more = refresh_connector(&mut wb, &mut c, false, &credentials, &cancel).await.unwrap();
        assert_eq!(more.rows, 2);
        let (_, rows, _) = wb.data().rows("SELECT source_file FROM t_dir ORDER BY _rid", &[], 10).unwrap();
        let names = format!("{rows:?}");
        assert!(names.find("2026/11/s.csv").unwrap() < names.find("2026/t.csv").unwrap(), "{names}");
        let _ = std::fs::remove_dir_all(folder);
    }

}
