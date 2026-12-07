//! Running a CellX project without the app window.
//!
//! This crate holds what the desktop app and a headless run share: refreshing
//! saved data connections (local files, REST APIs, databases) into a
//! [`cellx_core::Workbook`], finding the secrets those connections need, and
//! carrying out a project's automatic reports ([`runner::run`]).
//! Nothing here knows about the app's state or windows; the app's commands
//! only lock their workbook and call these functions.

pub mod cli;
pub mod credentials;
pub mod history;
pub mod lock;
pub mod os_task;
pub mod refresh;
mod rest;
pub mod runner;
pub mod schedule;
pub mod webhook;

use std::fmt;

pub use cli::cli_main;
pub use credentials::Credentials;
pub use runner::{run, RunOptions, RunRecord, RunStatus};

/// Why a refresh failed. The kinds matter to a scheduled run: a missing or
/// refused credential stops the schedule, a changed column layout is never
/// accepted without a person.
#[derive(Debug)]
pub enum RefreshError {
    /// From the workbook or data store; the app shows it in its own language.
    Core(cellx_core::CellxError),
    /// The secret could not be found or used: the OS credential store is not
    /// available, the saved secret is for another address, or an environment
    /// variable is incomplete.
    Credential(String),
    /// The server refused the credentials (HTTP 401 or 403, a database login error).
    Auth(String),
    /// The source's columns changed. The message starts with `SCHEMA_DRIFT:`,
    /// which the app recognises to ask whether to accept the new layout.
    SchemaDrift(String),
    /// Any other failure: network, file, response format, limits.
    Failed(String),
}

impl RefreshError {
    /// True for errors that another try with the same secret will not fix.
    pub fn is_credential(&self) -> bool {
        matches!(self, RefreshError::Credential(_) | RefreshError::Auth(_))
    }
}

impl fmt::Display for RefreshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RefreshError::Core(e) => write!(f, "{e}"),
            RefreshError::Credential(m) | RefreshError::Auth(m) | RefreshError::SchemaDrift(m) | RefreshError::Failed(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for RefreshError {}

impl From<cellx_core::CellxError> for RefreshError {
    fn from(e: cellx_core::CellxError) -> Self {
        RefreshError::Core(e)
    }
}

impl From<cellx_connect::ConnectError> for RefreshError {
    fn from(e: cellx_connect::ConnectError) -> Self {
        if e.is_auth() {
            RefreshError::Auth(e.0)
        } else {
            RefreshError::Failed(e.0)
        }
    }
}

/// Plain messages are [`RefreshError::Failed`].
impl From<String> for RefreshError {
    fn from(message: String) -> Self {
        RefreshError::Failed(message)
    }
}

impl From<&str> for RefreshError {
    fn from(message: &str) -> Self {
        RefreshError::Failed(message.to_string())
    }
}

pub type Result<T> = std::result::Result<T, RefreshError>;

fn failed(message: impl Into<String>) -> RefreshError {
    RefreshError::Failed(message.into())
}
