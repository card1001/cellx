//! 시트 그룹: the grouped sheets come with every call.
use cellx_core::sheet_group::{GroupEdit, GroupOutcome, GroupTabs};
use tauri::State;

use crate::commands::{edit as edit_book, err, info, lock, AppState, BookInfo, CmdResult};

#[tauri::command]
pub async fn group_edit(state: State<'_, AppState>, sheets: Vec<u32>, active: u32, edit: GroupEdit) -> CmdResult<GroupOutcome> {
    edit_book(&state, |wb| wb.group_edit(&sheets, active, &edit))
}

#[tauri::command]
pub async fn group_tabs(state: State<'_, AppState>, sheets: Vec<u32>, op: GroupTabs) -> CmdResult<BookInfo> {
    let mut book = lock(&state)?;
    book.wb.group_tabs(&sheets, &op).map_err(err)?;
    book.dirty = true;
    book.edits += 1;
    info(&mut book)
}
