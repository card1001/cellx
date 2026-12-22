//! 해 찾기 (Solver). Solving runs as a data job, so that its progress shows
//! and it can be cancelled while the workbook is locked.

use cellx_core::solver::{SolverModel, SolverResult};
use cellx_core::workbook::RecalcStats;
use tauri::State;

use crate::commands::{err, lock, AppState, CmdResult};
use crate::data_jobs::{self, DataJobState};

#[tauri::command]
pub async fn solver_model(state: State<'_, AppState>, sheet: u32) -> CmdResult<SolverModel> {
    Ok(lock(&state)?.wb.solver_model(sheet))
}

#[tauri::command]
pub async fn set_solver_model(state: State<'_, AppState>, model: SolverModel) -> CmdResult<()> {
    let mut book = lock(&state)?;
    book.wb.set_solver_model(model).map_err(err)?;
    book.dirty = true;
    book.edits += 1;
    Ok(())
}

/// Solves the model kept for the sheet and leaves the sheet as it was.
#[tauri::command]
pub async fn solve_model(state: State<'_, AppState>, jobs: State<'_, DataJobState>, sheet: u32) -> CmdResult<SolverResult> {
    let label = lock(&state)?.wb.solver_model(sheet).objective;
    data_jobs::run(&state, &jobs, "solve", label, false, |wb| wb.solve(sheet))
}

/// 해 보존: one undo step.
#[tauri::command]
pub async fn keep_solution(state: State<'_, AppState>, sheet: u32, values: Vec<(i32, i32, f64)>) -> CmdResult<RecalcStats> {
    let mut book = lock(&state)?;
    let stats = book.wb.keep_solution(sheet, &values).map_err(err)?;
    book.dirty = true;
    book.edits += 1;
    Ok(stats)
}
