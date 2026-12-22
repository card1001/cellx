//! 조사식 창 (수식 → 조사식 창): cells whose value and formula stay in view
//! whatever sheet is on screen. Saved in the project as watches.json.
//!
//! Adding and deleting are steps of the undo history, so that a watch that was
//! added after rows moved comes back to the right cell when they move back.

use serde::{Deserialize, Serialize};

use crate::error::{CellxError, Result};
use crate::extras::parse_range;
use crate::refs::{column_name, Axis};
use crate::workbook::{CellRange, Workbook};

/// More would neither fit a panel nor be read after every recalculation for free.
pub const MAX_WATCHES: usize = 1000;

/// A watched cell (1-based row and column).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Watch {
    pub sheet: u32,
    pub row: i32,
    pub col: i32,
}

/// A line of the watch window.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct WatchView {
    #[serde(flatten)]
    pub at: Watch,
    pub sheet_name: String,
    /// Address without the sheet: `B4`.
    pub cell: String,
    /// A defined name for exactly this cell; empty: none.
    pub name: String,
    /// The value as the cell shows it.
    pub value: String,
    /// Empty for a constant.
    pub formula: String,
}

impl Workbook {
    /// Every watch with what its cell holds now, in the order they were added.
    pub fn watches(&self) -> Result<Vec<WatchView>> {
        if self.watches.is_empty() {
            return Ok(Vec::new());
        }
        let sheets = self.sheet_names();
        // Names for one cell. A name of the whole workbook goes before a sheet's own.
        let mut names: std::collections::HashMap<(String, i32, i32), (bool, String)> = Default::default();
        for n in self.names() {
            let Some((Some(sheet), r0, c0, r1, c1)) = parse_range(n.formula.trim_start_matches('=')) else { continue };
            // Only a plain reference, not a formula that starts with one.
            let plain = n.formula.rsplit('!').next().unwrap_or_default().chars().all(|c| c.is_ascii_alphanumeric() || c == '$' || c == ':');
            if !plain || (r0, c0) != (r1, c1) {
                continue;
            }
            let own = n.scope.is_some();
            let entry = names.entry((sheet.to_lowercase(), r0, c0)).or_insert_with(|| (own, n.name.clone()));
            if entry.0 && !own {
                *entry = (own, n.name);
            }
        }
        self.watches
            .iter()
            .map(|w| {
                let sheet_name = sheets.get(w.sheet as usize).cloned().unwrap_or_default();
                let input = self.input(w.sheet, w.row, w.col)?;
                Ok(WatchView {
                    at: *w,
                    cell: format!("{}{}", column_name(w.col), w.row),
                    name: names.get(&(sheet_name.to_lowercase(), w.row, w.col)).map(|n| n.1.clone()).unwrap_or_default(),
                    value: self.model().get_formatted_cell_value(w.sheet, w.row, w.col)?,
                    formula: if input.starts_with('=') { input } else { String::new() },
                    sheet_name,
                })
            })
            .collect()
    }

    /// Watches every cell of a range not watched yet; returns how many were added.
    pub fn add_watches(&mut self, sheet: u32, range: CellRange) -> Result<usize> {
        self.model().workbook.worksheet(sheet)?;
        let r = range.normalized();
        let cells = (r.r1 - r.r0 + 1) as usize * (r.c1 - r.c0 + 1) as usize;
        let known = self.watches.iter().filter(|w| w.sheet == sheet && r.contains(w.row, w.col)).count();
        let added = cells - known;
        if self.watches.len() + added > MAX_WATCHES {
            return Err(CellxError::Calc(format!("조사식은 {MAX_WATCHES}개까지 추가할 수 있습니다")));
        }
        if added == 0 {
            return Ok(0);
        }
        let start = self.begin();
        for row in r.r0..=r.r1 {
            for col in r.c0..=r.c1 {
                let w = Watch { sheet, row, col };
                if !self.watches.contains(&w) {
                    self.watches.push(w);
                }
            }
        }
        self.commit(start)?;
        Ok(added)
    }

    pub fn delete_watches(&mut self, gone: &[Watch]) -> Result<()> {
        let start = self.begin();
        self.watches.retain(|w| !gone.contains(w));
        self.commit(start)?;
        Ok(())
    }

    pub(crate) fn saved_watches(&self) -> &[Watch] {
        &self.watches
    }

    /// The watches of a project; those outside its sheets are dropped.
    pub(crate) fn set_watches(&mut self, mut watches: Vec<Watch>) {
        let sheets = self.sheet_names().len() as u32;
        watches.retain(|w| {
            w.sheet < sheets && (1..=crate::refs::LAST_ROW).contains(&w.row) && (1..=crate::refs::LAST_COL).contains(&w.col)
        });
        watches.truncate(MAX_WATCHES);
        self.watches = watches;
    }

    /// Rows or columns inserted or deleted: watches stay with their cell, and
    /// go with it when it is deleted.
    pub(crate) fn shift_watches(&mut self, sheet: u32, axis: Axis, at: i32, count: i32) {
        self.watches.retain_mut(|w| {
            if w.sheet != sheet {
                return true;
            }
            let (v, last) = if axis == Axis::Row { (&mut w.row, crate::refs::LAST_ROW) } else { (&mut w.col, crate::refs::LAST_COL) };
            if *v < at {
                return true;
            }
            if count < 0 && *v < at - count {
                return false;
            }
            *v += count;
            *v <= last
        });
    }

    pub(crate) fn watches_after_sheet_delete(&mut self, sheet: u32) {
        self.watches.retain(|w| w.sheet != sheet);
        for w in &mut self.watches {
            if w.sheet > sheet {
                w.sheet -= 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(row: i32, col: i32) -> CellRange {
        CellRange { r0: row, c0: col, r1: row, c1: col }
    }

    fn book() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        wb.add_sheet().unwrap();
        wb.set_inputs(0, &[(1, 1, "10".into()), (2, 1, "20".into()), (3, 1, "=A1+A2".into())]).unwrap();
        wb.set_input(1, 1, 1, "=Sheet1!A3*2").unwrap();
        wb
    }

    fn cells(wb: &Workbook) -> Vec<String> {
        wb.watches().unwrap().iter().map(|w| format!("{}!{}", w.sheet_name, w.cell)).collect()
    }

    #[test]
    fn values_formulas_and_names_after_a_recalculation() {
        let mut wb = book();
        wb.add_name("합계", None, "Sheet1!$A$3").unwrap();
        wb.add_name("범위", None, "Sheet1!$A$1:$A$3").unwrap();
        assert_eq!(wb.add_watches(0, CellRange { r0: 2, c0: 1, r1: 3, c1: 1 }).unwrap(), 2);
        assert_eq!(wb.add_watches(1, cell(1, 1)).unwrap(), 1);
        // Already watched.
        assert_eq!(wb.add_watches(0, cell(3, 1)).unwrap(), 0);
        wb.set_input(0, 1, 1, "15").unwrap();
        let v = wb.watches().unwrap();
        assert_eq!((v[0].value.as_str(), v[0].formula.as_str(), v[0].name.as_str()), ("20", "", ""));
        assert_eq!((v[1].value.as_str(), v[1].formula.as_str(), v[1].name.as_str()), ("35", "=A1+A2", "합계"));
        assert_eq!((v[2].value.as_str(), v[2].sheet_name.as_str(), v[2].cell.as_str()), ("70", "Sheet2", "A1"));
    }

    #[test]
    fn watches_follow_rows_columns_and_sheets_and_undo() {
        let mut wb = book();
        wb.add_watches(0, cell(3, 1)).unwrap();
        wb.add_watches(1, cell(1, 1)).unwrap();
        wb.insert_rows(0, 1, 2).unwrap();
        wb.insert_columns(0, 1, 1).unwrap();
        assert_eq!(cells(&wb), ["Sheet1!B5", "Sheet2!A1"]);
        assert_eq!(wb.watches().unwrap()[0].value, "30");
        wb.rename_sheet(0, "매출 표").unwrap();
        assert_eq!(cells(&wb), ["매출 표!B5", "Sheet2!A1"]);
        wb.move_sheet(0, 1).unwrap();
        assert_eq!(cells(&wb), ["매출 표!B5", "Sheet2!A1"]);
        wb.delete_rows(1, 5, 1).unwrap();
        assert_eq!(cells(&wb), ["Sheet2!A1"]);
        wb.undo().unwrap();
        assert_eq!(cells(&wb), ["매출 표!B5", "Sheet2!A1"]);
        wb.delete_sheet(0).unwrap();
        assert_eq!(cells(&wb), ["매출 표!B5"]);
        wb.undo().unwrap();
        assert_eq!(cells(&wb), ["매출 표!B5", "Sheet2!A1"]);
        wb.copy_sheet(0, 0).unwrap();
        assert_eq!(cells(&wb), ["매출 표!B5", "Sheet2!A1"]);
    }

    #[test]
    fn adding_and_deleting_can_be_undone_and_are_limited() {
        let mut wb = book();
        wb.add_watches(0, CellRange { r0: 1, c0: 1, r1: 3, c1: 1 }).unwrap();
        wb.delete_watches(&[Watch { sheet: 0, row: 2, col: 1 }]).unwrap();
        assert_eq!(cells(&wb), ["Sheet1!A1", "Sheet1!A3"]);
        wb.undo().unwrap();
        assert_eq!(wb.watches().unwrap().len(), 3);
        wb.undo().unwrap();
        assert!(wb.watches().unwrap().is_empty());
        assert!(wb.add_watches(0, CellRange { r0: 1, c0: 1, r1: 1_048_576, c1: 1 }).is_err());
        assert!(wb.add_watches(9, cell(1, 1)).is_err());
    }

    #[test]
    fn watches_are_saved_in_the_project() {
        let mut wb = book();
        wb.add_watches(1, cell(1, 1)).unwrap();
        wb.add_watches(0, cell(3, 1)).unwrap();
        let path = crate::project::new_work_dir().unwrap().join("watch.cellx");
        crate::project::save_project(&mut wb, &path).unwrap();
        let back = crate::project::open_project(&path).unwrap();
        assert_eq!(cells(&back), ["Sheet2!A1", "Sheet1!A3"]);
        assert_eq!(back.watches().unwrap(), wb.watches().unwrap());
    }
}
