//! Tauri commands for saved data-transformation recipes.
use cellx_core::data::{TableInfo, TableProfile};
use cellx_core::project::SavedPipeline;
use cellx_core::transform::TransformPipeline;
use cellx_core::value::Scalar;
use serde::Serialize;
use tauri::State;

use crate::commands::AppState;

type CmdResult<T> = Result<T, String>;

#[derive(Debug, Clone, Serialize)]
pub struct TransformPreview {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Scalar>>,
    pub truncated: bool,
}


#[tauri::command]
pub async fn profile_data_table(state: State<'_, AppState>, table: String) -> CmdResult<TableProfile> {
    let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    book.wb.data().profile(&table).map_err(|e| e.to_string())
}

/// Runs data quality rules over a data sheet (it is not changed).
#[tauri::command]
pub async fn check_data_quality(
    state: State<'_, AppState>,
    table: String,
    rules: Vec<cellx_core::quality::QualityRule>,
) -> CmdResult<cellx_core::quality::QualityReport> {
    let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    book.wb.data().check_quality(&table, &rules).map_err(|e| e.to_string())
}

/// Keeps the rows breaking the rules as a new data sheet.
#[tauri::command]
pub async fn save_quality_failures(
    state: State<'_, AppState>,
    table: String,
    rules: Vec<cellx_core::quality::QualityRule>,
    output: String,
) -> CmdResult<cellx_core::data::TableInfo> {
    let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    let info = book.wb.save_quality_failures(&table, &rules, &output).map_err(|e| e.to_string())?;
    book.dirty = true;
    book.edits = book.edits.saturating_add(1);
    Ok(info)
}

#[tauri::command]
pub async fn transform_pipelines(state: State<'_, AppState>) -> CmdResult<Vec<SavedPipeline>> {
    let book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    Ok(book.pipelines.clone())
}

#[tauri::command]
pub async fn save_transform_pipeline(state: State<'_, AppState>, saved: SavedPipeline) -> CmdResult<Vec<SavedPipeline>> {
    if saved.id.trim().is_empty() || saved.id.len() > 80 {
        return Err("파이프라인 ID가 올바르지 않습니다".into());
    }
    if saved.name.trim().is_empty() || saved.name.len() > 120 {
        return Err("파이프라인 이름은 1~120자여야 합니다".into());
    }
    let mut saved = saved;
    let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    // SQL steps record the data sheets they read as the check finds them now.
    book.wb.data().fill_sql_step_tables(&mut saved.pipeline).map_err(|e| e.to_string())?;
    // Validate the complete recipe against the live source schema before persisting it.
    book.wb.data().plan_transform(&saved.pipeline).map_err(|e| e.to_string())?;
    if let Some(existing) = book.pipelines.iter_mut().find(|item| item.id == saved.id) {
        let mut replacement = saved;
        // The recipe screen does not send the imported query's M code back.
        if replacement.power_query.is_none() {
            replacement.power_query = existing.power_query.clone();
        }
        if existing.pipeline == replacement.pipeline {
            replacement.last_incremental_source_rid = existing.last_incremental_source_rid;
            replacement.incremental_source_signature = existing.incremental_source_signature.clone();
            replacement.incremental_output_table = existing.incremental_output_table.clone();
        } else {
            // A changed recipe invalidates the old row watermark.
            replacement.last_incremental_source_rid = None;
            replacement.incremental_source_signature = None;
            replacement.incremental_output_table = None;
        }
        *existing = replacement;
    } else {
        book.pipelines.push(saved);
    }
    book.pipelines.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    book.dirty = true;
    book.edits = book.edits.saturating_add(1);
    Ok(book.pipelines.clone())
}

#[tauri::command]
pub async fn delete_transform_pipeline(state: State<'_, AppState>, id: String) -> CmdResult<Vec<SavedPipeline>> {
    let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    let before = book.pipelines.len();
    book.pipelines.retain(|item| item.id != id);
    if before != book.pipelines.len() {
        book.dirty = true;
        book.edits = book.edits.saturating_add(1);
    }
    Ok(book.pipelines.clone())
}

#[tauri::command]
pub async fn preview_transform(state: State<'_, AppState>, pipeline: TransformPipeline) -> CmdResult<TransformPreview> {
    let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    let (columns, rows, truncated) = book.wb.data().preview_transform(&pipeline, 100).map_err(|e| e.to_string())?;
    Ok(TransformPreview { columns, rows, truncated })
}

#[tauri::command]
pub async fn execute_transform_pipeline(state: State<'_, AppState>, id: String, output_table: String) -> CmdResult<TableInfo> {
    let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
    let saved = book.pipelines.iter().find(|item| item.id == id)
        .ok_or_else(|| "저장된 파이프라인을 찾을 수 없습니다".to_string())?;
    let pipeline = saved.pipeline.clone();
    let result = book.wb.data().execute_transform(&output_table, &pipeline).map_err(|e| e.to_string())?;
    book.dirty = true;
    book.edits = book.edits.saturating_add(1);
    Ok(result)
}
