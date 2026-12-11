//! 검토 → 통합 문서 비교·수식 감사 (docs/design/workbook-compare.md 8절 3단계).
//!
//! `compare_workbooks` opens the files once and keeps them here, so the
//! side-by-side view (`compare_cells`) reads windows of cells without opening
//! them again. The open workbook can be the new side; it is read live.
use std::path::Path;

use cellx_core::compare::{CompareOptions, CompareReport};
use cellx_core::formula_audit::{AuditOptions, AuditReport};
use cellx_core::Workbook;
use parking_lot::Mutex;
use serde::Serialize;
use tauri::State;

use crate::commands::{err, lock, AppState, CmdResult};

struct Session {
    old: Workbook,
    /// None: the workbook open in the app.
    new: Option<Workbook>,
}

#[derive(Default)]
pub struct CompareState(Mutex<Option<Session>>);

/// Most cells the side-by-side view asks for at once.
const MAX_WINDOW_CELLS: i64 = 4_000;

/// Compares `old_path` with `new_path` (or, without it, the open workbook).
#[tauri::command]
pub async fn compare_workbooks(
    state: State<'_, AppState>,
    compare: State<'_, CompareState>,
    old_path: String,
    new_path: Option<String>,
    formats: bool,
    align_rows: bool,
) -> CmdResult<CompareReport> {
    let old = Workbook::open_xlsx(Path::new(&old_path)).map_err(err)?;
    let new = match &new_path {
        Some(p) => Some(Workbook::open_xlsx(Path::new(p)).map_err(err)?),
        None => None,
    };
    let opts = CompareOptions { formats, align_rows, align_cols: align_rows, ..CompareOptions::default() };
    let report = match &new {
        Some(n) => old.compare_with(n, &opts).map_err(err)?,
        None => {
            let book = lock(&state)?;
            old.compare_with(&book.wb, &opts).map_err(err)?
        }
    };
    *compare.0.lock() = Some(Session { old, new });
    Ok(report)
}

#[derive(Serialize, Debug, PartialEq)]
pub struct WindowCell {
    pub input: String,
    /// The value as the cell shows it (number format applied).
    pub text: String,
}

fn window(wb: &Workbook, sheet: u32, rows: (i32, i32), cols: (i32, i32)) -> CmdResult<Vec<Vec<WindowCell>>> {
    let (r0, r1) = (rows.0.max(1), rows.1.min(1_048_576));
    let (c0, c1) = (cols.0.max(1), cols.1.min(16_384));
    if r1 < r0 || c1 < c0 {
        return Ok(Vec::new());
    }
    if (r1 - r0 + 1) as i64 * (c1 - c0 + 1) as i64 > MAX_WINDOW_CELLS {
        return Err("비교 창이 너무 큽니다".into());
    }
    if wb.sheet_names().len() as u32 <= sheet {
        return Err("시트를 찾을 수 없습니다".into());
    }
    let model = wb.model();
    (r0..=r1)
        .map(|r| {
            (c0..=c1)
                .map(|c| {
                    Ok::<_, String>(WindowCell {
                        input: wb.input(sheet, r, c).map_err(err)?,
                        text: model.get_formatted_cell_value(sheet, r, c).unwrap_or_default(),
                    })
                })
                .collect::<CmdResult<Vec<WindowCell>>>()
        })
        .collect()
}

/// Cells `rows` × `cols` (1-based, inclusive) of one side of the last
/// comparison, row by row.
#[tauri::command]
pub async fn compare_cells(
    state: State<'_, AppState>,
    compare: State<'_, CompareState>,
    side: String,
    sheet: u32,
    rows: (i32, i32),
    cols: (i32, i32),
) -> CmdResult<Vec<Vec<WindowCell>>> {
    let session = compare.0.lock();
    let s = session.as_ref().ok_or("비교 결과가 없습니다")?;
    match (side.as_str(), &s.new) {
        ("old", _) => window(&s.old, sheet, rows, cols),
        ("new", Some(n)) => window(n, sheet, rows, cols),
        ("new", None) => {
            let book = lock(&state)?;
            window(&book.wb, sheet, rows, cols)
        }
        _ => Err(format!("알 수 없는 쪽: {side}")),
    }
}

/// Frees the workbooks kept for the side-by-side view.
#[tauri::command]
pub async fn compare_close(compare: State<'_, CompareState>) -> CmdResult<()> {
    *compare.0.lock() = None;
    Ok(())
}

/// 수식 감사 of the open workbook.
#[tauri::command]
pub async fn audit_formulas(state: State<'_, AppState>, blank_references: bool) -> CmdResult<AuditReport> {
    let book = lock(&state)?;
    book.wb.audit_formulas(&AuditOptions { blank_references, ..AuditOptions::default() }).map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_reads_inputs_and_shown_values() {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 1, 1, "2").unwrap();
        wb.set_input(0, 1, 2, "=A1*3").unwrap();
        let w = window(&wb, 0, (1, 2), (1, 2)).unwrap();
        assert_eq!(w.len(), 2);
        assert_eq!(w[0][0], WindowCell { input: "2".into(), text: "2".into() });
        assert_eq!(w[0][1], WindowCell { input: "=A1*3".into(), text: "6".into() });
        assert_eq!(w[1][1].input, "");
        // Clipped to the sheet, refused when too large, unknown sheet.
        assert_eq!(window(&wb, 0, (0, 1), (0, 1)).unwrap().len(), 1);
        assert!(window(&wb, 0, (1, 1000), (1, 100)).is_err());
        assert!(window(&wb, 3, (1, 1), (1, 1)).is_err());
    }
}
