//! Help while typing into cells: 셀 내용 자동 완성 and 자동 고침.

use cellx_core::entry_assist::AutoCorrect;
use cellx_core::workbook::RecalcStats;
use tauri::State;

use crate::commands::{edit, read, AppState, CmdResult};

#[tauri::command]
pub async fn column_entries(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<Vec<String>> {
    read(&state, |wb| wb.column_entries(sheet, row, col))
}

#[tauri::command]
pub async fn autocorrect_cell(
    state: State<'_, AppState>,
    sheet: u32,
    row: i32,
    col: i32,
    before: String,
    options: AutoCorrect,
) -> CmdResult<Option<RecalcStats>> {
    edit(&state, |wb| wb.autocorrect_cell(sheet, row, col, &before, &options))
}
