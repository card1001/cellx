//! 파일 → 문서 검사.
use cellx_core::inspect::Category;
use tauri::State;

use crate::commands::{info, lock, AppState, BookInfo, CmdResult};

#[tauri::command]
pub async fn inspect_document(state: State<'_, AppState>) -> CmdResult<Vec<Category>> {
    let mut book = lock(&state)?;
    let assets = book.assets();
    book.wb.inspect(&assets).map_err(|e| e.to_string())
}

/// Removes one category, from the workbook and from what the project keeps beside it.
#[tauri::command]
pub async fn remove_inspected(state: State<'_, AppState>, category: String) -> CmdResult<BookInfo> {
    let mut book = lock(&state)?;
    let mut assets = book.assets();
    book.wb.remove_inspected(&category, &mut assets).map_err(|e| e.to_string())?;
    book.pipelines = assets.pipelines;
    book.connectors = assets.connectors;
    book.transform_runs = assets.transform_runs;
    book.reports = assets.reports;
    book.mashup = assets.power_query;
    book.dirty = true;
    book.edits += 1;
    info(&mut book)
}
