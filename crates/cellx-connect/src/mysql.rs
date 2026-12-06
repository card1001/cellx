//! MySQL and MariaDB: one query in a read-only transaction, its rows written
//! as CSV while they arrive.
//!
//! The text protocol is used, so every value comes as the server's own text
//! (dates as `2026-01-31`, decimals exactly), which the CSV import then types.

use std::path::Path;

use mysql_async::prelude::Queryable;

use crate::{cancelled_error, check_read_query, err, Cancel, Limits, Result, SqlSource, TlsMode};

pub const SCHEMES: &[&str] = &["mysql", "mariadb"];
pub const DEFAULT_PORT: u16 = 3306;

pub fn parse(address: &str) -> Result<SqlSource> {
    SqlSource::parse(address, DEFAULT_PORT, SCHEMES)
}

/// Certificates the operating system trusts, so a company CA installed on the
/// machine is accepted as it is for PostgreSQL.
fn tls_options() -> mysql_async::SslOpts {
    let roots = rustls_native_certs::load_native_certs()
        .certs
        .into_iter()
        .map(|cert| cert.as_ref().to_vec().into())
        .collect();
    mysql_async::SslOpts::default().with_root_certs(roots)
}

/// `cancel` stops it: a second connection asks the server to KILL QUERY, and the file goes.
pub async fn query_to_csv(source: &SqlSource, password: Option<&str>, query: &str, out: &Path, limits: Limits, cancel: &Cancel) -> Result<u64> {
    let running = std::sync::Mutex::new(None);
    let result = tokio::select! {
        result = run(source, password, query, out, limits, &running) => result,
        _ = cancel.cancelled() => {
            let running = running.lock().ok().and_then(|mut r| r.take());
            if let Some((id, opts)) = running {
                let kill = async move {
                    if let Ok(mut other) = mysql_async::Conn::new(opts).await {
                        let _ = other.query_drop(format!("KILL QUERY {id}")).await;
                        let _ = other.disconnect().await;
                    }
                };
                let _ = tokio::time::timeout(std::time::Duration::from_secs(5), kill).await;
            }
            Err(cancelled_error())
        }
    };
    if result.is_err() {
        let _ = std::fs::remove_file(out);
    }
    result
}

async fn run(
    source: &SqlSource,
    password: Option<&str>,
    query: &str,
    out: &Path,
    limits: Limits,
    running: &std::sync::Mutex<Option<(u32, mysql_async::OptsBuilder)>>,
) -> Result<u64> {
    let query = check_read_query(query)?;
    // A read-only transaction does not stop SELECT … INTO OUTFILE from writing
    // a file on the server.
    if crate::sql::mentions_server_file_output(&query) {
        return Err(err("INTO OUTFILE / INTO DUMPFILE는 서버에 파일을 쓰므로 실행하지 않습니다"));
    }
    if password.is_some() && !source.may_send_password() {
        return Err(err("암호화하지 않은 연결(sslmode=disable)로는 이 PC(localhost) 밖으로 비밀번호를 보내지 않습니다"));
    }
    let mut opts = mysql_async::OptsBuilder::default()
        .ip_or_hostname(source.host.clone())
        .tcp_port(source.port)
        .user(Some(source.user.clone()))
        .pass(password.map(str::to_string))
        .db_name(Some(source.database.clone()))
        .prefer_socket(false);
    if source.tls == TlsMode::Require {
        opts = opts.ssl_opts(tls_options());
    }
    let for_kill = opts.clone();
    let mut conn = tokio::time::timeout(limits.connect_timeout, mysql_async::Conn::new(opts))
        .await
        .map_err(|_| err("MySQL 서버에 연결하는 데 시간이 너무 오래 걸립니다"))?
        .map_err(connect_error)?;
    if let Ok(mut slot) = running.lock() {
        *slot = Some((conn.id(), for_kill));
    }

    // MAX_EXECUTION_TIME stops a SELECT on the server (MySQL 5.7.8+; MariaDB
    // ignores the variable, so the error is not fatal there).
    let timeout_ms = limits.statement_timeout.as_millis().min(u32::MAX as u128);
    let _ = conn.query_drop(format!("SET SESSION MAX_EXECUTION_TIME = {timeout_ms}")).await;
    let _ = conn.query_drop(format!("SET SESSION max_statement_time = {}", timeout_ms / 1000)).await;
    conn.query_drop("START TRANSACTION READ ONLY").await.map_err(query_error)?;

    let mut result = conn.query_iter(query.as_str()).await.map_err(query_error)?;
    let columns: Vec<String> = result.columns_ref().iter().map(|c| c.name_str().into_owned()).collect();
    if columns.is_empty() {
        return Err(err("조회 결과에 열이 없습니다"));
    }
    let file = std::fs::File::create(out).map_err(|e| err(format!("임시 파일을 만들 수 없습니다: {e}")))?;
    let counter = Counting { inner: std::io::BufWriter::with_capacity(1 << 20, file), written: 0 };
    let mut writer = csv::Writer::from_writer(counter);
    writer.write_record(&columns).map_err(write_error)?;
    let mut record: Vec<Vec<u8>> = Vec::with_capacity(columns.len());
    let mut rows: u64 = 0;
    while let Some(row) = result.next().await.map_err(query_error)? {
        record.clear();
        for value in row.unwrap() {
            record.push(match value {
                mysql_async::Value::NULL => Vec::new(),
                mysql_async::Value::Bytes(bytes) => bytes,
                // The text protocol sends text; other variants appear only in
                // the binary protocol, but keep their SQL form just in case.
                other => other.as_sql(true).trim_matches('\'').as_bytes().to_vec(),
            });
        }
        writer.write_record(&record).map_err(write_error)?;
        rows += 1;
        // The CSV writer buffers; flush now and then so the count is current.
        if rows % 1024 == 0 {
            writer.flush().map_err(|e| err(format!("임시 파일에 쓰지 못했습니다: {e}")))?;
        }
        if writer.get_ref().written > limits.max_bytes {
            drop(result);
            let _ = conn.disconnect().await;
            return Err(err(format!("조회 결과가 {} MB 제한을 넘었습니다. 조건이나 열을 줄여 주세요", limits.max_bytes >> 20)));
        }
    }
    drop(result);
    let mut counter = writer.into_inner().map_err(|e| err(format!("임시 파일에 쓰지 못했습니다: {e}")))?;
    std::io::Write::flush(&mut counter).map_err(|e| err(format!("임시 파일에 쓰지 못했습니다: {e}")))?;
    let written = counter.written;
    if written > limits.max_bytes {
        let _ = conn.disconnect().await;
        return Err(err(format!("조회 결과가 {} MB 제한을 넘었습니다. 조건이나 열을 줄여 주세요", limits.max_bytes >> 20)));
    }
    let _ = conn.query_drop("ROLLBACK").await;
    let _ = conn.disconnect().await;
    Ok(written)
}

/// Counts bytes on their way to the file, for the size limit.
struct Counting<W> {
    inner: W,
    written: u64,
}

impl<W: std::io::Write> std::io::Write for Counting<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn write_error(e: csv::Error) -> crate::ConnectError {
    err(format!("임시 파일에 쓰지 못했습니다: {e}"))
}

fn connect_error(e: mysql_async::Error) -> crate::ConnectError {
    match e {
        mysql_async::Error::Server(server) if is_auth_code(server.code) => {
            crate::auth_err(format!("MySQL에 연결하지 못했습니다: {}", server.message))
        }
        mysql_async::Error::Server(server) => err(format!("MySQL에 연결하지 못했습니다: {}", server.message)),
        other => err(format!("MySQL에 연결하지 못했습니다: {other}")),
    }
}

/// 1045 ER_ACCESS_DENIED_ERROR (wrong user or password), 1698
/// ER_ACCESS_DENIED_NO_PASSWORD_ERROR, 1862 ER_MUST_CHANGE_PASSWORD_LOGIN.
fn is_auth_code(code: u16) -> bool {
    matches!(code, 1045 | 1698 | 1862)
}

fn query_error(e: mysql_async::Error) -> crate::ConnectError {
    match e {
        mysql_async::Error::Server(server) => err(format!("MySQL 쿼리 오류: {}", server.message)),
        other => err(format!("MySQL 쿼리 오류: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_refusals_are_auth_errors() {
        assert!(is_auth_code(1045) && is_auth_code(1698) && is_auth_code(1862));
        assert!(!is_auth_code(1049), "unknown database is not a password problem");
        let server = |code| mysql_async::Error::Server(mysql_async::ServerError { code, message: "m".into(), state: "28000".into() });
        assert!(connect_error(server(1045)).is_auth());
        assert!(!connect_error(server(1049)).is_auth());
        assert_eq!(connect_error(server(1045)).0, "MySQL에 연결하지 못했습니다: m");
    }

    /// Runs against a real server when CELLX_TEST_MYSQL is set, e.g.
    /// `mysql://root@127.0.0.1/mysql?sslmode=disable` with the password in
    /// CELLX_TEST_MYSQL_PASSWORD (CI starts one as a service).
    fn server() -> Option<(SqlSource, Option<String>)> {
        let address = std::env::var("CELLX_TEST_MYSQL").ok()?;
        Some((parse(&address).unwrap(), std::env::var("CELLX_TEST_MYSQL_PASSWORD").ok()))
    }

    #[tokio::test]
    async fn a_query_streams_as_csv_and_cannot_write() {
        let Some((source, password)) = server() else { return };
        let out = std::env::temp_dir().join(format!("cellx-my-{}.csv", std::process::id()));
        query_to_csv(
            &source,
            password.as_deref(),
            "SELECT 1 AS id, '서울' AS region, CAST('12.50' AS DECIMAL(10,2)) AS amount, DATE '2026-01-31' AS day, NULL AS blank, 'a,\"b\"' AS quoted \
             UNION ALL SELECT 2, 'x', 3, DATE '2026-02-01', NULL, '' ;",
            &out,
            Limits::default(),
            &Cancel::default(),
        )
        .await
        .unwrap();
        let text = std::fs::read_to_string(&out).unwrap();
        let _ = std::fs::remove_file(&out);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "id,region,amount,day,blank,quoted");
        assert_eq!(lines[1], "1,서울,12.50,2026-01-31,,\"a,\"\"b\"\"\"");
        assert_eq!(lines.len(), 3);

        // A write inside the read-only transaction fails.
        let mut admin = mysql_async::Conn::new(
            mysql_async::OptsBuilder::default()
                .ip_or_hostname(source.host.clone())
                .tcp_port(source.port)
                .user(Some(source.user.clone()))
                .pass(password.clone())
                .db_name(Some(source.database.clone())),
        )
        .await
        .unwrap();
        admin.query_drop("CREATE TABLE IF NOT EXISTS cellx_test_t (n INT)").await.unwrap();
        admin.query_drop("DROP FUNCTION IF EXISTS cellx_writes").await.unwrap();
        admin
            .query_drop("CREATE FUNCTION cellx_writes() RETURNS INT DETERMINISTIC BEGIN INSERT INTO cellx_test_t VALUES (1); RETURN 1; END")
            .await
            .unwrap();
        let write = query_to_csv(&source, password.as_deref(), "SELECT cellx_writes() AS n", &out, Limits::default(), &Cancel::default()).await;
        assert!(write.unwrap_err().0.to_ascii_lowercase().contains("read only"));
        let rows: Vec<i64> = admin.query("SELECT COUNT(*) FROM cellx_test_t").await.unwrap();
        assert_eq!(rows, vec![0], "nothing was written");
        let file = query_to_csv(&source, password.as_deref(), "SELECT 1 INTO OUTFILE '/tmp/x'", &out, Limits::default(), &Cancel::default()).await;
        assert!(file.unwrap_err().0.contains("OUTFILE"));
        assert!(!out.exists());

        let small = Limits { max_bytes: 64, ..Limits::default() };
        let too_big = query_to_csv(&source, password.as_deref(), "SELECT REPEAT('x', 200) AS x", &out, small, &Cancel::default()).await;
        assert!(too_big.unwrap_err().0.contains("제한"));
        assert!(!out.exists());
        let _ = admin.disconnect().await;
    }
    #[tokio::test]
    async fn a_cancelled_query_stops_on_the_server() {
        let Some((source, password)) = server() else { return };
        let out = std::env::temp_dir().join(format!("cellx-my-cancel-{}.csv", std::process::id()));
        let cancel = Cancel::new();
        let later = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(800)).await;
            later.cancel();
        });
        let started = std::time::Instant::now();
        let result = query_to_csv(&source, password.as_deref(), "SELECT SLEEP(30) AS cellx_cancel_probe", &out, Limits::default(), &cancel).await;
        assert_eq!(result.unwrap_err().0, "쿼리를 취소했습니다");
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        assert!(!out.exists());

        let mut admin = mysql_async::Conn::new(
            mysql_async::OptsBuilder::default()
                .ip_or_hostname(source.host.clone())
                .tcp_port(source.port)
                .user(Some(source.user.clone()))
                .pass(password.clone())
                .db_name(Some(source.database.clone())),
        )
        .await
        .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let running: Vec<i64> = admin
            .query("SELECT COUNT(*) FROM information_schema.PROCESSLIST WHERE INFO LIKE '%cellx_cancel_probe%' AND ID <> CONNECTION_ID()")
            .await
            .unwrap();
        assert_eq!(running, vec![0], "the server is no longer running the query");
        let _ = admin.disconnect().await;
    }

}
