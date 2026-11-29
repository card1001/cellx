//! PostgreSQL: the result of one query, streamed as CSV by the server itself
//! (`COPY (query) TO STDOUT`), inside a read-only transaction.

use std::path::Path;
use std::sync::Arc;

use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;
use tokio_postgres::config::SslMode;

use crate::{check_read_query, err, Limits, Result, SqlSource, TlsMode};

/// Schemes a PostgreSQL address may start with.
pub const SCHEMES: &[&str] = &["postgres", "postgresql"];
pub const DEFAULT_PORT: u16 = 5432;

pub fn parse(address: &str) -> Result<SqlSource> {
    SqlSource::parse(address, DEFAULT_PORT, SCHEMES)
}

fn tls_connector() -> Result<tokio_postgres_rustls::MakeRustlsConnect> {
    let mut roots = rustls::RootCertStore::empty();
    // Company databases are often signed by a company CA installed on the
    // machine, so trust what the system trusts.
    let found = rustls_native_certs::load_native_certs();
    for cert in found.certs {
        let _ = roots.add(cert);
    }
    if roots.is_empty() {
        return Err(err("이 PC에서 신뢰하는 인증서를 찾지 못해 TLS 연결을 확인할 수 없습니다"));
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| err(e.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(tokio_postgres_rustls::MakeRustlsConnect::new(config))
}

/// Runs `query` against `source` and writes its result to `out` as CSV with a
/// header row. Returns the bytes written. `out` is removed if anything fails.
pub async fn query_to_csv(source: &SqlSource, password: Option<&str>, query: &str, out: &Path, limits: Limits) -> Result<u64> {
    let result = run(source, password, query, out, limits).await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(out).await;
    }
    result
}

async fn run(source: &SqlSource, password: Option<&str>, query: &str, out: &Path, limits: Limits) -> Result<u64> {
    let query = check_read_query(query)?;
    if password.is_some() && !source.may_send_password() {
        return Err(err("암호화하지 않은 연결(sslmode=disable)로는 이 PC(localhost) 밖으로 비밀번호를 보내지 않습니다"));
    }
    let mut config = tokio_postgres::Config::new();
    config
        .host(&source.host)
        .port(source.port)
        .user(&source.user)
        .dbname(&source.database)
        .application_name("CellX")
        .connect_timeout(limits.connect_timeout);
    if let Some(password) = password {
        config.password(password);
    }
    let client = match source.tls {
        TlsMode::Require => {
            config.ssl_mode(SslMode::Require);
            let (client, connection) = config.connect(tls_connector()?).await.map_err(connect_error)?;
            tokio::spawn(async move {
                let _ = connection.await;
            });
            client
        }
        TlsMode::Disable => {
            config.ssl_mode(SslMode::Disable);
            let (client, connection) = config.connect(tokio_postgres::NoTls).await.map_err(connect_error)?;
            tokio::spawn(async move {
                let _ = connection.await;
            });
            client
        }
    };

    // Read only, whatever the query calls; the server stops it past the timeout.
    let timeout_ms = limits.statement_timeout.as_millis().min(i32::MAX as u128);
    client
        .batch_execute(&format!("BEGIN READ ONLY; SET LOCAL statement_timeout = {timeout_ms}"))
        .await
        .map_err(query_error)?;
    let copy = format!("COPY ({query}) TO STDOUT WITH (FORMAT csv, HEADER true)");
    let stream = client.copy_out(copy.as_str()).await.map_err(query_error)?;
    futures_util::pin_mut!(stream);
    let file = tokio::fs::File::create(out).await.map_err(|e| err(format!("임시 파일을 만들 수 없습니다: {e}")))?;
    let mut writer = tokio::io::BufWriter::with_capacity(1 << 20, file);
    let mut written: u64 = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(query_error)?;
        written += chunk.len() as u64;
        if written > limits.max_bytes {
            return Err(err(format!(
                "조회 결과가 {} MB 제한을 넘었습니다. 조건이나 열을 줄여 주세요",
                limits.max_bytes >> 20
            )));
        }
        writer.write_all(&chunk).await.map_err(|e| err(format!("임시 파일에 쓰지 못했습니다: {e}")))?;
    }
    writer.flush().await.map_err(|e| err(format!("임시 파일에 쓰지 못했습니다: {e}")))?;
    let _ = client.batch_execute("ROLLBACK").await;
    if written == 0 {
        return Err(err("조회 결과가 비어 있습니다"));
    }
    Ok(written)
}

fn connect_error(e: tokio_postgres::Error) -> crate::ConnectError {
    match e.as_db_error() {
        Some(db) => err(format!("PostgreSQL에 연결하지 못했습니다: {}", db.message())),
        None => err(format!("PostgreSQL에 연결하지 못했습니다: {e}")),
    }
}

fn query_error(e: tokio_postgres::Error) -> crate::ConnectError {
    match e.as_db_error() {
        Some(db) => {
            let position = match db.position() {
                Some(tokio_postgres::error::ErrorPosition::Original(p)) => format!(" (위치 {p})"),
                _ => String::new(),
            };
            err(format!("PostgreSQL 쿼리 오류: {}{position}", db.message()))
        }
        None => err(format!("PostgreSQL 쿼리 오류: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs against a real server when CELLX_TEST_POSTGRES is set, e.g.
    /// `postgres://postgres@localhost/postgres?sslmode=disable` with the
    /// password in CELLX_TEST_POSTGRES_PASSWORD (CI starts one as a service).
    fn server() -> Option<(SqlSource, Option<String>)> {
        let address = std::env::var("CELLX_TEST_POSTGRES").ok()?;
        Some((parse(&address).unwrap(), std::env::var("CELLX_TEST_POSTGRES_PASSWORD").ok()))
    }

    #[tokio::test]
    async fn a_query_streams_as_csv_and_cannot_write() {
        let Some((source, password)) = server() else { return };
        let dir = std::env::temp_dir();
        let out = dir.join(format!("cellx-pg-{}.csv", std::process::id()));
        let bytes = query_to_csv(
            &source,
            password.as_deref(),
            "SELECT g AS id, 'row ' || g AS label, (g % 2 = 0) AS even, NULL::int AS empty, 'a,\"b\"' AS quoted \
             FROM generate_series(1, 3) g ORDER BY g;",
            &out,
            Limits::default(),
        )
        .await
        .unwrap();
        let text = std::fs::read_to_string(&out).unwrap();
        let _ = std::fs::remove_file(&out);
        assert_eq!(bytes as usize, text.len());
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "id,label,even,empty,quoted");
        assert_eq!(lines[1], "1,row 1,f,,\"a,\"\"b\"\"\"");
        assert_eq!(lines.len(), 4);

        // Writes fail inside the read-only transaction, even through a function.
        let mut setup = tokio_postgres::Config::new();
        setup.host(&source.host).port(source.port).user(&source.user).dbname(&source.database);
        if let Some(p) = &password {
            setup.password(p);
        }
        let (admin, connection) = setup.connect(tokio_postgres::NoTls).await.unwrap();
        tokio::spawn(connection);
        admin.batch_execute("CREATE SEQUENCE IF NOT EXISTS cellx_test_seq").await.unwrap();
        let write = query_to_csv(&source, password.as_deref(), "SELECT nextval('cellx_test_seq')", &out, Limits::default()).await;
        assert!(write.unwrap_err().0.contains("read-only"));
        assert!(!out.exists(), "a failed query leaves no file");

        let small = Limits { max_bytes: 64, ..Limits::default() };
        let too_big = query_to_csv(&source, password.as_deref(), "SELECT repeat('x', 100)", &out, small).await;
        assert!(too_big.unwrap_err().0.contains("제한"));
        assert!(!out.exists());
    }

    #[tokio::test]
    async fn plain_text_passwords_stay_on_this_machine() {
        let source = parse("postgres://u@db.example.com/db?sslmode=disable").unwrap();
        let out = std::env::temp_dir().join("cellx-pg-never.csv");
        let e = query_to_csv(&source, Some("pw"), "SELECT 1", &out, Limits::default()).await.unwrap_err();
        assert!(e.0.contains("localhost"));
    }
}
