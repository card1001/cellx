//! 파일 → 암호 설정: the password files are encrypted with, and the file of
//! the command line that waits for one.

use std::sync::Mutex;

use cellx_core::{crypt::Password, CellxError};
use tauri::State;

use crate::commands::{err, info, lock, AppState, BookInfo, CmdResult};
use crate::recovery::RecoveryState;

/// A file given at start that needs a password; the UI takes it and asks.
#[derive(Default)]
pub struct LockedFile(pub Mutex<Option<String>>);

/// Errors of opening a file: a code for the two the UI answers with a
/// password prompt, the message otherwise.
pub(crate) fn open_error(e: CellxError) -> String {
    match e {
        CellxError::PasswordRequired | CellxError::PasswordWrong => e.code().to_string(),
        e => err(e),
    }
}

/// Sets, changes or (with nothing) removes the password of the open workbook.
/// It applies from the next save.
#[tauri::command]
pub async fn set_file_password(
    state: State<'_, AppState>,
    recovery: State<'_, RecoveryState>,
    password: Option<String>,
) -> CmdResult<BookInfo> {
    let password = password.map(Password::new);
    let mut book = lock(&state)?;
    book.wb.set_password(password).map_err(err)?;
    book.dirty = true;
    book.edits += 1;
    // The recovery copy made before is plain or under the old password.
    if let Ok(mut r) = recovery.0.lock() {
        r.clear();
    }
    info(&mut book)
}

#[tauri::command]
pub async fn take_locked_file(locked: State<'_, LockedFile>) -> CmdResult<Option<String>> {
    Ok(locked.0.lock().ok().and_then(|mut path| path.take()))
}
