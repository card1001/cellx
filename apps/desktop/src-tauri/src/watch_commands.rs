//! 조사식 창 and 예측 시트.
use cellx_core::forecast::{ForecastInfo, ForecastOptions};
use cellx_core::watch::{Watch, WatchView};
use cellx_core::workbook::CellRange;
use tauri::State;

use crate::commands::{edit, read, AppState, CmdResult};

/// Every watch with its value: one call for the whole window.
#[tauri::command]
pub async fn watches(state: State<'_, AppState>) -> CmdResult<Vec<WatchView>> {
    read(&state, |wb| wb.watches())
}

#[tauri::command]
pub async fn add_watches(state: State<'_, AppState>, sheet: u32, range: CellRange) -> CmdResult<usize> {
    edit(&state, |wb| wb.add_watches(sheet, range))
}

#[tauri::command]
pub async fn delete_watches(state: State<'_, AppState>, watches: Vec<Watch>) -> CmdResult<()> {
    edit(&state, |wb| wb.delete_watches(&watches))
}

#[tauri::command]
pub async fn forecast_info(state: State<'_, AppState>, sheet: u32, timeline: String, values: String) -> CmdResult<ForecastInfo> {
    read(&state, |wb| wb.forecast_info(sheet, &timeline, &values))
}

#[tauri::command]
pub async fn forecast_sheet(state: State<'_, AppState>, sheet: u32, options: ForecastOptions) -> CmdResult<u32> {
    edit(&state, |wb| wb.forecast_sheet(sheet, &options))
}
