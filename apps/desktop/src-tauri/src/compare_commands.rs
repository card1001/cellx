//! 검토 → 통합 문서 비교·수식 감사 (docs/design/workbook-compare.md 8절 3단계).
//!
//! `compare_workbooks` opens the files once and keeps them here, so the
//! side-by-side view (`compare_cells`) reads windows of cells without opening
//! them again. The open workbook can be the new side; it is read live.
use std::path::Path;

use cellx_core::compare::{CompareOptions, CompareReport};
use cellx_core::compare_export::report_workbook;
use cellx_core::formula_audit::{AuditOptions, AuditReport};
use cellx_core::Workbook;
use parking_lot::Mutex;
use serde::Serialize;
use tauri::State;

use crate::commands::{err, lock, AppState, CmdResult};

struct Session {
    password: Option<cellx_core::crypt::Password>,
    old: Workbook,
    /// None: the workbook open in the app.
    new: Option<Workbook>,
    /// The new side's file, read again for the colored copy (None: the open workbook).
    new_path: Option<String>,
    report: CompareReport,
    old_label: String,
    new_label: String,
}

fn file_label(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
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
    // Reports and copies of a protected workbook are protected too.
    let mut password = None;
    let (report, new_label) = match &new {
        Some(n) => (old.compare_with(n, &opts).map_err(err)?, new_path.as_deref().map(|p| file_label(Path::new(p))).unwrap_or_default()),
        None => {
            let book = lock(&state)?;
            let label = book.path.as_deref().map(file_label).unwrap_or_else(|| "열린 통합 문서".into());
            password = book.wb.password().cloned();
            (old.compare_with(&book.wb, &opts).map_err(err)?, label)
        }
    };
    let old_label = file_label(Path::new(&old_path));
    *compare.0.lock() = Some(Session { old, new, new_path, report: report.clone(), old_label, new_label, password });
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

/// Writes the 차이 보고서 (summary, a list sheet per changed sheet, rules)
/// to `path`, as `cellx compare --report` does.
fn write_report(s: &Session, path: &Path) -> CmdResult<()> {
    let (mut wb, _) = report_workbook(&s.report, &s.old_label, &s.new_label).map_err(err)?;
    wb.keep_password_of(s.password.as_ref()).map_err(err)?;
    wb.save_xlsx(path).map_err(err)
}

/// Writes a copy of the new side with its differences colored and the old
/// contents in memos (`cellx compare --marked`). The open workbook is first
/// written to `path` and read back, so it is not changed.
fn write_marked(s: &Session, open: Option<&Workbook>, path: &Path) -> CmdResult<()> {
    let mut copy = match (&s.new_path, open) {
        (Some(p), _) => Workbook::open_xlsx(Path::new(p)).map_err(err)?,
        // Copied in memory: a protected workbook is not written out plain.
        (None, Some(wb)) => Workbook::from_xlsx_package(&wb.xlsx_bytes().map_err(err)?, "Copy").map_err(err)?,
        (None, None) => return Err("열린 통합 문서가 없습니다".into()),
    };
    copy.keep_password_of(open.and_then(Workbook::password).or(s.password.as_ref())).map_err(err)?;
    copy.mark_differences(&s.report, true).map_err(err)?;
    copy.save_xlsx(path).map_err(err)
}

/// Saves the last comparison: `kind` "report" (차이 보고서 xlsx) or
/// "marked" (색칠한 사본 of the new side).
#[tauri::command]
pub async fn compare_export(
    state: State<'_, AppState>,
    compare: State<'_, CompareState>,
    kind: String,
    path: String,
) -> CmdResult<()> {
    let session = compare.0.lock();
    let s = session.as_ref().ok_or("비교 결과가 없습니다")?;
    let path = Path::new(&path);
    match kind.as_str() {
        "report" => write_report(s, path),
        "marked" if s.new_path.is_some() => write_marked(s, None, path),
        "marked" => {
            let book = lock(&state)?;
            write_marked(s, Some(&book.wb), path)
        }
        _ => Err(format!("알 수 없는 내보내기: {kind}")),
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
    fn exports_report_and_marked_copy() {
        let dir = std::env::temp_dir().join(format!("cellx-cmp-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut a = Workbook::new().unwrap();
        a.set_input(0, 1, 1, "1").unwrap();
        a.set_input(0, 2, 1, "2").unwrap();
        let mut b = Workbook::new().unwrap();
        b.set_input(0, 1, 1, "1").unwrap();
        b.set_input(0, 2, 1, "3").unwrap();
        let (old_path, new_path) = (dir.join("old.xlsx"), dir.join("new.xlsx"));
        a.save_xlsx(&old_path).unwrap();
        b.save_xlsx(&new_path).unwrap();
        let old = Workbook::open_xlsx(&old_path).unwrap();
        let new = Workbook::open_xlsx(&new_path).unwrap();
        let report = old.compare_with(&new, &CompareOptions::default()).unwrap();
        let mut s = Session {
            password: None,
            old,
            new: Some(new),
            new_path: Some(new_path.to_string_lossy().to_string()),
            report,
            old_label: "old.xlsx".into(),
            new_label: "new.xlsx".into(),
        };
        let out = dir.join("report.xlsx");
        write_report(&s, &out).unwrap();
        let r = Workbook::open_xlsx(&out).unwrap();
        assert!(r.sheet_names().len() >= 2, "summary and a list sheet");
        // The colored copy keeps the new values and gets a memo with the old one.
        let marked = dir.join("marked.xlsx");
        write_marked(&s, None, &marked).unwrap();
        let m = Workbook::open_xlsx(&marked).unwrap();
        assert_eq!(m.input(0, 2, 1).unwrap(), "3");
        assert_eq!(Workbook::open_xlsx(&new_path).unwrap().input(0, 2, 1).unwrap(), "3");
        // The open workbook as the new side is copied, not changed.
        s.new_path = None;
        let open = s.new.take().unwrap();
        let marked_open = dir.join("marked-open.xlsx");
        write_marked(&s, Some(&open), &marked_open).unwrap();
        assert_eq!(Workbook::open_xlsx(&marked_open).unwrap().input(0, 2, 1).unwrap(), "3");
        assert!(write_marked(&s, None, &marked_open).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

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
