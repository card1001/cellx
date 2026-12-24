//! Threaded comments (댓글).
use cellx_core::threads::CommentThread;
use cellx_core::workbook::RecalcStats;
use tauri::State;

use crate::commands::{edit, read, AppState, CmdResult};

#[tauri::command]
pub async fn comment_threads(state: State<'_, AppState>, sheet: Option<u32>) -> CmdResult<Vec<CommentThread>> {
    read(&state, |wb| Ok(wb.comment_threads(sheet)))
}

#[tauri::command]
pub async fn add_comment(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, author: String, text: String) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.add_comment(sheet, row, col, &author, &text))
}

#[tauri::command]
pub async fn edit_comment(state: State<'_, AppState>, id: String, author: String, text: String) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.edit_comment(&id, &author, &text))
}

#[tauri::command]
pub async fn delete_comment(state: State<'_, AppState>, id: String, author: String) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.delete_comment(&id, &author))
}

#[tauri::command]
pub async fn resolve_comment(state: State<'_, AppState>, id: String, resolved: bool) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.resolve_comment(&id, resolved))
}
