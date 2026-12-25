//! Connections from CellX to databases.
//!
//! Every connector does the same thing: run one read-only query and write its
//! result as a CSV file with a header row. The data store then imports that
//! file the way it imports any CSV (type inference, encoding, row ids), so a
//! database result and a file behave the same afterwards.
//!
//! What a project file stores is only the address and the query
//! ([`SqlSource`]); the password is passed in by the caller, which keeps it in
//! the operating system's credential store.

pub mod mysql;
pub mod postgres;
pub mod sqlserver;
mod sql;

pub use sql::{check_read_query, ReadQueryError};

use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

/// How the connection is encrypted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsMode {
    /// TLS with the server certificate checked against the system's trusted roots.
    Require,
    /// No TLS. Allowed only to this machine (see [`SqlSource::may_send_password`]).
    Disable,
}

/// A database address as a project stores it: no password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlSource {
    pub host: String,
    pub port: u16,
    /// A SQL Server named instance whose port SQL Browser is asked for.
    pub instance: Option<String>,
    pub database: String,
    pub user: String,
    pub tls: TlsMode,
}

/// What went wrong, in words for the user, and what kind of failure it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectError(pub String, pub ErrorKind);

/// Kinds of failure a caller treats differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ErrorKind {
    #[default]
    Other,
    /// The server refused the user name or password (wrong, missing or
    /// expired). Trying again with the same password does not help and can
    /// lock the account, so a scheduled run stops instead.
    Auth,
}

impl ConnectError {
    pub fn is_auth(&self) -> bool {
        self.1 == ErrorKind::Auth
    }
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConnectError {}

impl From<ReadQueryError> for ConnectError {
    fn from(e: ReadQueryError) -> Self {
        ConnectError(e.to_string(), ErrorKind::Other)
    }
}

pub type Result<T> = std::result::Result<T, ConnectError>;

/// Where a query's CSV goes.
pub enum Output<'a> {
    /// A file, removed if anything fails.
    File(&'a Path),
    /// The caller's writer (an encrypted file, say).
    Writer(&'a mut (dyn Write + Send)),
}

impl<'a> From<&'a Path> for Output<'a> {
    fn from(path: &'a Path) -> Self {
        Output::File(path)
    }
}

impl<'a> From<&'a PathBuf> for Output<'a> {
    fn from(path: &'a PathBuf) -> Self {
        Output::File(path)
    }
}

impl Output<'_> {
    fn open(&mut self) -> Result<Box<dyn Write + Send + '_>> {
        match self {
            Output::File(path) => {
                let file = std::fs::File::create(path).map_err(|e| err(format!("임시 파일을 만들 수 없습니다: {e}")))?;
                Ok(Box::new(std::io::BufWriter::with_capacity(1 << 20, file)))
            }
            Output::Writer(writer) => Ok(Box::new(&mut **writer)),
        }
    }

    fn discard(self) {
        if let Output::File(path) = self {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn err(message: impl Into<String>) -> ConnectError {
    ConnectError(message.into(), ErrorKind::Other)
}

fn auth_err(message: impl Into<String>) -> ConnectError {
    ConnectError(message.into(), ErrorKind::Auth)
}

impl SqlSource {
    /// Parses `postgres://user@host:5432/database?sslmode=require`.
    /// A password in the address is refused: it would end up in the project file.
    pub fn parse(address: &str, default_port: u16, schemes: &[&str]) -> Result<Self> {
        let url = url::Url::parse(address.trim()).map_err(|e| err(format!("연결 주소가 올바르지 않습니다: {e}")))?;
        if !schemes.contains(&url.scheme()) {
            return Err(err(format!("연결 주소는 {}:// 로 시작해야 합니다", schemes[0])));
        }
        if url.password().is_some() {
            return Err(err("연결 주소에 비밀번호를 넣지 마세요. 비밀번호는 따로 입력하면 OS 자격 증명 저장소에 보관됩니다"));
        }
        let host = url.host_str().filter(|h| !h.is_empty()).ok_or_else(|| err("연결 주소에 서버 이름이 없습니다"))?;
        let user = percent_decode(url.username());
        if user.is_empty() {
            return Err(err("연결 주소에 사용자 이름이 없습니다 (예: postgres://사용자@서버/DB)"));
        }
        let database = percent_decode(url.path().trim_start_matches('/'));
        if database.is_empty() {
            return Err(err("연결 주소에 데이터베이스 이름이 없습니다"));
        }
        let mut tls = TlsMode::Require;
        for (key, value) in url.query_pairs() {
            if key == "sslmode" {
                tls = match value.as_ref() {
                    "require" | "verify-full" | "verify-ca" => TlsMode::Require,
                    "disable" => TlsMode::Disable,
                    other => return Err(err(format!("sslmode={other}는 지원하지 않습니다 (require 또는 disable)"))),
                };
            }
        }
        Ok(SqlSource {
            host: host.trim_matches(['[', ']']).to_string(),
            port: url.port().unwrap_or(default_port),
            instance: None,
            database,
            user,
            tls,
        })
    }

    /// Where a saved password belongs: it is sent only to the server it was entered for.
    pub fn origin(&self, scheme: &str) -> String {
        // A named instance keeps its name: its port changes between restarts.
        match &self.instance {
            Some(instance) => format!("{scheme}://{}@{}\\{}", self.user, self.host, instance.to_ascii_uppercase()),
            None => format!("{scheme}://{}@{}:{}", self.user, self.host, self.port),
        }
    }

    /// A password travels unencrypted only to this machine.
    pub fn may_send_password(&self) -> bool {
        self.tls == TlsMode::Require || is_loopback(&self.host)
    }
}

fn is_loopback(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

fn percent_decode(text: &str) -> String {
    url::form_urlencoded::parse(format!("x={text}").as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

/// Stops a running query from another task: the import dialog's Cancel button.
/// Each connector also asks its server to stop the query, so it does not keep
/// running there after the app has given up on it.
#[derive(Debug, Default)]
pub struct Cancel {
    flag: std::sync::atomic::AtomicBool,
    notify: tokio::sync::Notify,
}

impl Cancel {
    pub fn new() -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self::default())
    }

    pub fn cancel(&self) {
        self.flag.store(true, std::sync::atomic::Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Resolves once [`Cancel::cancel`] has been called.
    pub async fn cancelled(&self) {
        loop {
            let notified = self.notify.notified();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

/// The error a cancelled query ends with.
pub fn cancelled_error() -> ConnectError {
    err("쿼리를 취소했습니다")
}

/// Limits for one query.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Largest CSV written; the query is stopped past it.
    pub max_bytes: u64,
    /// How long the server may run the query.
    pub statement_timeout: std::time::Duration,
    /// How long connecting may take.
    pub connect_timeout: std::time::Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_bytes: 4 << 30,
            statement_timeout: std::time::Duration::from_secs(30 * 60),
            connect_timeout: std::time::Duration::from_secs(20),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_an_address_without_a_password() {
        let s = SqlSource::parse("postgres://report%40corp@db.example.com/sales%20db?sslmode=require", 5432, &["postgres", "postgresql"]).unwrap();
        assert_eq!(s.host, "db.example.com");
        assert_eq!(s.port, 5432);
        assert_eq!(s.user, "report@corp");
        assert_eq!(s.database, "sales db");
        assert_eq!(s.tls, TlsMode::Require);
        assert_eq!(s.origin("postgres"), "postgres://report@corp@db.example.com:5432");
    }

    #[test]
    fn refuses_passwords_in_the_address_and_plain_text_passwords_to_other_machines() {
        assert!(SqlSource::parse("postgres://u:secret@h/db", 5432, &["postgres"]).is_err());
        assert!(SqlSource::parse("mysql://u@h/db", 5432, &["postgres"]).is_err());
        assert!(SqlSource::parse("postgres://h/db", 5432, &["postgres"]).is_err());
        assert!(SqlSource::parse("postgres://u@h/", 5432, &["postgres"]).is_err());
        assert!(SqlSource::parse("postgres://u@h/db?sslmode=prefer", 5432, &["postgres"]).is_err());
        let plain = SqlSource::parse("postgres://u@db.example.com:6543/db?sslmode=disable", 5432, &["postgres"]).unwrap();
        assert_eq!(plain.port, 6543);
        assert!(!plain.may_send_password());
        let local = SqlSource::parse("postgres://u@localhost/db?sslmode=disable", 5432, &["postgres"]).unwrap();
        assert!(local.may_send_password());
    }
}
