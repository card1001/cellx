//! Microsoft SQL Server: one query inside a transaction that is always rolled
//! back, its rows written as CSV while they arrive.
//!
//! SQL Server has no read-only transaction. A SELECT cannot change data except
//! `SELECT … INTO` a new table, which the rollback undoes; the connection also
//! asks for read-only intent, so an availability group sends it to a readable
//! secondary. A login with read permissions only is still the real guard, as
//! the documentation says.

use std::path::Path;

use futures_util::TryStreamExt;
use tiberius::{AuthMethod, Client, ColumnData, Config, EncryptionLevel, FromSql, QueryItem};
use tokio::net::TcpStream;
use tokio_util::compat::TokioAsyncWriteCompatExt;

use crate::{cancelled_error, check_read_query, err, Cancel, Limits, Result, SqlSource, TlsMode};

pub const SCHEMES: &[&str] = &["sqlserver", "mssql"];
pub const DEFAULT_PORT: u16 = 1433;

pub fn parse(address: &str) -> Result<SqlSource> {
    SqlSource::parse(address, DEFAULT_PORT, SCHEMES)
}

/// `cancel` stops it: the connection is dropped, which ends the request on the
/// server and rolls the transaction back.
pub async fn query_to_csv(source: &SqlSource, password: Option<&str>, query: &str, out: &Path, limits: Limits, cancel: &Cancel) -> Result<u64> {
    let result = tokio::select! {
        result = run(source, password, query, out, limits) => result,
        _ = cancel.cancelled() => Err(cancelled_error()),
    };
    if result.is_err() {
        let _ = std::fs::remove_file(out);
    }
    result
}

async fn run(source: &SqlSource, password: Option<&str>, query: &str, out: &Path, limits: Limits) -> Result<u64> {
    let query = check_read_query(query)?;
    if password.is_some() && !source.may_send_password() {
        return Err(err("암호화하지 않은 연결(sslmode=disable)로는 이 PC(localhost) 밖으로 비밀번호를 보내지 않습니다"));
    }
    let mut config = Config::new();
    config.host(&source.host);
    config.port(source.port);
    config.database(&source.database);
    config.application_name("CellX");
    config.readonly(true);
    config.authentication(AuthMethod::sql_server(&source.user, password.unwrap_or("")));
    config.encryption(match source.tls {
        TlsMode::Require => EncryptionLevel::Required,
        TlsMode::Disable => EncryptionLevel::NotSupported,
    });

    let connect = async {
        let tcp = TcpStream::connect(config.get_addr()).await.map_err(|e| err(format!("SQL Server에 연결하지 못했습니다: {e}")))?;
        tcp.set_nodelay(true).ok();
        Client::connect(config, tcp.compat_write()).await.map_err(connect_error)
    };
    let mut client = tokio::time::timeout(limits.connect_timeout, connect)
        .await
        .map_err(|_| err("SQL Server에 연결하는 데 시간이 너무 오래 걸립니다"))??;

    client
        .simple_query("SET XACT_ABORT ON; SET LOCK_TIMEOUT 60000; BEGIN TRANSACTION")
        .await
        .map_err(query_error)?
        .into_results()
        .await
        .map_err(query_error)?;
    let written = tokio::time::timeout(limits.statement_timeout, write_rows(&mut client, &query, out, limits))
        .await
        .map_err(|_| err("쿼리가 제한 시간 안에 끝나지 않았습니다"));
    // Whatever happened, nothing the query did stays.
    if let Ok(stream) = client.simple_query("IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION").await {
        let _ = stream.into_results().await;
    }
    let _ = client.close().await;
    written?
}

async fn write_rows(
    client: &mut Client<tokio_util::compat::Compat<TcpStream>>,
    query: &str,
    out: &Path,
    limits: Limits,
) -> Result<u64> {
    let mut stream = client.simple_query(query).await.map_err(query_error)?;
    let file = std::fs::File::create(out).map_err(|e| err(format!("임시 파일을 만들 수 없습니다: {e}")))?;
    let mut writer = csv::Writer::from_writer(std::io::BufWriter::with_capacity(1 << 20, file));
    let mut written: u64 = 0;
    let mut header_done = false;
    let mut record: Vec<String> = Vec::new();
    while let Some(item) = stream.try_next().await.map_err(query_error)? {
        match item {
            QueryItem::Metadata(meta) => {
                // Only the first result set is read.
                if header_done {
                    break;
                }
                let names: Vec<&str> = meta.columns().iter().map(|c| c.name()).collect();
                written += names.iter().map(|n| n.len() as u64 + 1).sum::<u64>();
                writer.write_record(&names).map_err(write_error)?;
                header_done = true;
            }
            QueryItem::Row(row) => {
                if row.result_index() > 0 {
                    break;
                }
                record.clear();
                for data in row.into_iter() {
                    record.push(text(&data).unwrap_or_default());
                }
                // CSV quoting adds a little; the limit is approximate by design.
                written += record.iter().map(|v| v.len() as u64 + 1).sum::<u64>();
                if written > limits.max_bytes {
                    return Err(err(format!("조회 결과가 {} MB 제한을 넘었습니다. 조건이나 열을 줄여 주세요", limits.max_bytes >> 20)));
                }
                writer.write_record(&record).map_err(write_error)?;
            }
        }
    }
    if !header_done {
        return Err(err("조회 결과에 열이 없습니다"));
    }
    writer.flush().map_err(|e| err(format!("임시 파일에 쓰지 못했습니다: {e}")))?;
    Ok(written)
}

/// A value as text the CSV import reads back to the same thing: numbers as
/// they are, dates in ISO form, bits as TRUE/FALSE, NULL as an empty field.
fn text(data: &ColumnData<'static>) -> Option<String> {
    match data {
        ColumnData::U8(v) => v.map(|x| x.to_string()),
        ColumnData::I16(v) => v.map(|x| x.to_string()),
        ColumnData::I32(v) => v.map(|x| x.to_string()),
        ColumnData::I64(v) => v.map(|x| x.to_string()),
        ColumnData::F32(v) => v.map(|x| x.to_string()),
        ColumnData::F64(v) => v.map(|x| x.to_string()),
        ColumnData::Bit(v) => v.map(|b| if b { "TRUE".to_string() } else { "FALSE".to_string() }),
        ColumnData::String(v) => v.as_ref().map(|s| s.to_string()),
        ColumnData::Guid(v) => v.map(|g| g.to_string()),
        ColumnData::Numeric(v) => v.map(|n| n.to_string()),
        ColumnData::Xml(v) => v.as_ref().map(|x| x.to_string()),
        ColumnData::Binary(v) => v.as_ref().map(|b| b.iter().map(|byte| format!("{byte:02X}")).collect()),
        ColumnData::Date(_) => chrono::NaiveDate::from_sql(data).ok().flatten().map(|d| d.format("%Y-%m-%d").to_string()),
        ColumnData::Time(_) => chrono::NaiveTime::from_sql(data).ok().flatten().map(|t| t.format("%H:%M:%S%.f").to_string()),
        ColumnData::DateTime(_) | ColumnData::SmallDateTime(_) | ColumnData::DateTime2(_) => chrono::NaiveDateTime::from_sql(data)
            .ok()
            .flatten()
            .map(|d| d.format("%Y-%m-%d %H:%M:%S%.f").to_string()),
        ColumnData::DateTimeOffset(_) => chrono::DateTime::<chrono::FixedOffset>::from_sql(data)
            .ok()
            .flatten()
            .map(|d| d.format("%Y-%m-%d %H:%M:%S%.f%:z").to_string()),
    }
}

fn message(e: &tiberius::error::Error) -> String {
    match e {
        tiberius::error::Error::Server(token) => token.message().to_string(),
        other => other.to_string(),
    }
}

fn connect_error(e: tiberius::error::Error) -> crate::ConnectError {
    let text = format!("SQL Server에 연결하지 못했습니다: {}", message(&e));
    match &e {
        tiberius::error::Error::Server(token) if is_auth_code(token.code()) => crate::auth_err(text),
        _ => err(text),
    }
}

/// 18456 login failed, 18486 account locked, 18487/18488 password expired or must be changed.
fn is_auth_code(code: u32) -> bool {
    matches!(code, 18456 | 18486 | 18487 | 18488)
}

fn query_error(e: tiberius::error::Error) -> crate::ConnectError {
    err(format!("SQL Server 쿼리 오류: {}", message(&e)))
}

fn write_error(e: csv::Error) -> crate::ConnectError {
    err(format!("임시 파일에 쓰지 못했습니다: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_refusals_are_auth_errors() {
        assert!(is_auth_code(18456) && is_auth_code(18488));
        assert!(!is_auth_code(4060), "cannot open database is not a password problem");
    }

    /// Runs against a real server when CELLX_TEST_SQLSERVER is set, e.g.
    /// `sqlserver://sa@127.0.0.1/master?sslmode=disable` with the password in
    /// CELLX_TEST_SQLSERVER_PASSWORD (CI starts one as a service).
    fn server() -> Option<(SqlSource, Option<String>)> {
        let address = std::env::var("CELLX_TEST_SQLSERVER").ok()?;
        Some((parse(&address).unwrap(), std::env::var("CELLX_TEST_SQLSERVER_PASSWORD").ok()))
    }

    #[tokio::test]
    async fn a_query_streams_as_csv_and_leaves_nothing_behind() {
        let Some((source, password)) = server() else { return };
        let out = std::env::temp_dir().join(format!("cellx-ms-{}.csv", std::process::id()));
        query_to_csv(
            &source,
            password.as_deref(),
            "SELECT 1 AS id, N'서울' AS region, CAST(12.50 AS DECIMAL(10,2)) AS amount, CAST('2026-01-31' AS DATE) AS day, \
             CAST('2026-01-31T10:20:30' AS DATETIME2) AS at, CAST(1 AS BIT) AS ok, NULL AS empty, 'a,\"b\"' AS quoted",
            &out,
            Limits::default(),
            &Cancel::default(),
        )
        .await
        .unwrap();
        let text = std::fs::read_to_string(&out).unwrap();
        let _ = std::fs::remove_file(&out);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "id,region,amount,day,at,ok,empty,quoted");
        assert_eq!(lines[1], "1,서울,12.50,2026-01-31,2026-01-31 10:20:30,TRUE,,\"a,\"\"b\"\"\"");

        // SELECT … INTO creates a table; the rollback takes it away again.
        let into = query_to_csv(&source, password.as_deref(), "SELECT 1 AS n INTO cellx_test_made", &out, Limits::default(), &Cancel::default()).await;
        let _ = std::fs::remove_file(&out);
        let _ = into;
        let check = query_to_csv(
            &source,
            password.as_deref(),
            "SELECT COUNT(*) AS n FROM sys.tables WHERE name = 'cellx_test_made'",
            &out,
            Limits::default(),
            &Cancel::default(),
        )
        .await
        .unwrap();
        let text = std::fs::read_to_string(&out).unwrap();
        let _ = std::fs::remove_file(&out);
        assert!(check > 0);
        assert_eq!(text.lines().nth(1), Some("0"), "the table made by SELECT INTO was rolled back");

        let small = Limits { max_bytes: 64, ..Limits::default() };
        let too_big = query_to_csv(&source, password.as_deref(), "SELECT REPLICATE('x', 200) AS x", &out, small, &Cancel::default()).await;
        assert!(too_big.unwrap_err().0.contains("제한"));
        assert!(!out.exists());
    }
}
