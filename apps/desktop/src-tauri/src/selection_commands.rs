//! Commands for selections of several ranges (Ctrl+click): each edit is one undo step.
use cellx_core::cell_move::{ShiftHow, TableEdit};
use cellx_core::cell_styles::CellStyleGallery;
use cellx_core::datatools::Validation;
use cellx_core::go_to_special::{GoToKind, GoToResult};
use cellx_core::multi_range::{ClearWhat, FormatChange, LineEdit};
use cellx_core::objects::CfRuleInput;
use cellx_core::refs::Axis;
use cellx_core::workbook::{CellRange, RecalcStats, SelectionStats};
use tauri::State;

use crate::commands::{edit, read, AppState, CmdResult};

#[tauri::command]
pub async fn cell_style_gallery(state: State<'_, AppState>, sheet: u32, row: i32, col: i32) -> CmdResult<CellStyleGallery> {
    read(&state, |wb| wb.cell_style_gallery(sheet, row, col))
}

#[tauri::command]
pub async fn apply_cell_style(state: State<'_, AppState>, sheet: u32, ranges: Vec<CellRange>, name: String) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.apply_cell_style(sheet, &ranges, &name))
}

#[tauri::command]
pub async fn create_cell_style(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, name: String) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.create_cell_style(sheet, row, col, &name))
}

#[tauri::command]
pub async fn update_cell_style(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, name: String) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.update_cell_style(sheet, row, col, &name))
}

#[tauri::command]
pub async fn rename_cell_style(state: State<'_, AppState>, name: String, new_name: String) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.rename_cell_style(&name, &new_name))
}

#[tauri::command]
pub async fn delete_cell_style(state: State<'_, AppState>, name: String) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.delete_cell_style(&name))
}

#[tauri::command]
pub async fn clear_ranges(state: State<'_, AppState>, sheet: u32, ranges: Vec<CellRange>, what: ClearWhat) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.clear_ranges(sheet, &ranges, what))
}

#[tauri::command]
pub async fn insert_checkboxes(state: State<'_, AppState>, sheet: u32, ranges: Vec<CellRange>) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.insert_checkboxes(sheet, &ranges))
}

#[tauri::command]
pub async fn toggle_checkboxes(state: State<'_, AppState>, sheet: u32, ranges: Vec<CellRange>) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.toggle_checkboxes(sheet, &ranges))
}

#[tauri::command]
pub async fn format_ranges(state: State<'_, AppState>, sheet: u32, ranges: Vec<CellRange>, change: FormatChange) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.format_ranges(sheet, &ranges, &change))
}

#[tauri::command]
pub async fn fill_ranges(state: State<'_, AppState>, sheet: u32, ranges: Vec<CellRange>, row: i32, col: i32, input: String) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.fill_ranges(sheet, &ranges, (row, col), &input))
}

#[tauri::command]
pub async fn selection_stats_of(state: State<'_, AppState>, sheet: u32, ranges: Vec<CellRange>) -> CmdResult<SelectionStats> {
    read(&state, |wb| wb.selection_stats_of(sheet, &ranges))
}

#[tauri::command]
pub async fn edit_lines(state: State<'_, AppState>, sheet: u32, rows: bool, ranges: Vec<CellRange>, change: LineEdit) -> CmdResult<RecalcStats> {
    let axis = if rows { Axis::Row } else { Axis::Column };
    edit(&state, |wb| wb.edit_lines(sheet, axis, &ranges, change))
}

/// 셀 삽입·삭제 (Ctrl+Shift+'+', Ctrl+'-').
#[tauri::command]
pub async fn move_cells(state: State<'_, AppState>, sheet: u32, ranges: Vec<CellRange>, insert: bool, how: ShiftHow) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.move_cells(sheet, &ranges, insert, how))
}

/// 복사한 셀 삽입, 잘라낸 셀 삽입.
#[tauri::command]
pub async fn insert_copied(state: State<'_, AppState>, sheet: u32, row: i32, col: i32, right: bool) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.insert_copied(sheet, row, col, right))
}

/// 표 행·열 삽입과 삭제.
#[tauri::command]
pub async fn edit_table_lines(state: State<'_, AppState>, sheet: u32, range: CellRange, rows: bool, change: TableEdit) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.edit_table_lines(sheet, range, rows, change))
}

#[tauri::command]
pub async fn copy_ranges(state: State<'_, AppState>, sheet: u32, ranges: Vec<CellRange>, cut: bool) -> CmdResult<String> {
    read(&state, |wb| wb.copy_ranges(sheet, &ranges, cut))
}

#[tauri::command]
pub async fn add_conditional_format_to(state: State<'_, AppState>, sheet: u32, ranges: Vec<CellRange>, rule: CfRuleInput) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.add_conditional_format_to(sheet, &ranges, rule))
}

#[tauri::command]
pub async fn set_validation_of(state: State<'_, AppState>, sheet: u32, ranges: Vec<CellRange>, rule: Option<Validation>) -> CmdResult<RecalcStats> {
    edit(&state, |wb| wb.set_validation_of(sheet, &ranges, rule))
}

/// 이동 옵션: the cells of one kind, looked for in `ranges` (or the sheet when that is one cell).
#[tauri::command]
pub async fn go_to_special(state: State<'_, AppState>, sheet: u32, ranges: Vec<CellRange>, row: i32, col: i32, kind: GoToKind) -> CmdResult<GoToResult> {
    read(&state, |wb| wb.go_to_special(sheet, &ranges, (row, col), kind))
}
