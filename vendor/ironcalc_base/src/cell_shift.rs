//! CellX: where cells and references go when cells are inserted or deleted.
//!
//! [`CellShift`] is one insertion or deletion in a band of columns (cells move
//! down or up) or of rows (cells move right or left). A band that is as wide as
//! the sheet is the insertion or deletion of whole rows or columns, so both use
//! the same rules, which are Excel's: a reference follows when it lies wholly
//! inside the band, a range grows or shrinks with what is inserted into or
//! deleted from it, and what is deleted altogether becomes `#REF!`. A range that
//! is only partly in the band stays as it is.

use bitcode::{Decode, Encode};

use crate::constants::{LAST_COLUMN, LAST_ROW};
use crate::model::Model;
use crate::row_insert::FormulaBefore;
use crate::types::{ArrayKind, Cell};
use crate::user_model::history::Diff;
use crate::UserModel;

/// (first row, first column, last row, last column)
pub type Rect = (i32, i32, i32, i32);

/// `count` cells inserted before `at` (or deleted from `at` on when `count` is
/// negative) in the band `first..=last`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Encode, Decode)]
pub struct CellShift {
    /// Cells move right or left: `at` is a column and the band is rows.
    /// Otherwise they move down or up: `at` is a row and the band is columns.
    pub columns: bool,
    pub at: i32,
    pub count: i32,
    pub first: i32,
    pub last: i32,
}

impl CellShift {
    /// Whole rows, or whole columns.
    pub fn lines(columns: bool, at: i32, count: i32) -> CellShift {
        let last = if columns { LAST_ROW } else { LAST_COLUMN };
        CellShift { columns, at, count, first: 1, last }
    }

    /// The cells of `r` inserted (the cells there move right or down) or
    /// deleted (those after them move left or up).
    pub fn cells(r: Rect, columns: bool, insert: bool) -> CellShift {
        let (r0, c0, r1, c1) = (r.0.min(r.2), r.1.min(r.3), r.0.max(r.2), r.1.max(r.3));
        let sign = if insert { 1 } else { -1 };
        if columns {
            CellShift { columns, at: c0, count: sign * (c1 - c0 + 1), first: r0, last: r1 }
        } else {
            CellShift { columns, at: r0, count: sign * (r1 - r0 + 1), first: c0, last: c1 }
        }
    }

    /// Whether whole rows or columns move.
    pub fn whole(&self) -> bool {
        self.first == 1 && self.last == if self.columns { LAST_ROW } else { LAST_COLUMN }
    }

    /// The shift that takes this one back.
    pub fn inverse(&self) -> CellShift {
        CellShift { count: -self.count, ..*self }
    }

    /// The last row or column cells can move to.
    pub fn end(&self) -> i32 {
        if self.columns { LAST_COLUMN } else { LAST_ROW }
    }

    /// The last deleted row or column (`at - 1` for an insertion).
    fn deleted_end(&self) -> i32 {
        self.at - self.count.min(0) - 1
    }

    /// A cell as (place along the shift, place across it).
    fn split(&self, row: i32, column: i32) -> (i32, i32) {
        if self.columns { (column, row) } else { (row, column) }
    }

    fn join(&self, along: i32, across: i32) -> (i32, i32) {
        if self.columns { (across, along) } else { (along, across) }
    }

    fn in_band(&self, across: i32) -> bool {
        (self.first..=self.last).contains(&across)
    }

    /// The new place of `v` in the band; `None` when it is deleted or leaves
    /// the sheet.
    pub fn index(&self, v: i32) -> Option<i32> {
        if v < self.at {
            Some(v)
        } else if v <= self.deleted_end() {
            None
        } else {
            Some(v + self.count).filter(|v| *v <= self.end())
        }
    }

    /// The new extent of `a..=b` (`a <= b`) in the band: it grows, shrinks or
    /// moves; `None` when nothing of it is left.
    pub fn span(&self, a: i32, b: i32) -> Option<(i32, i32)> {
        if a <= 1 && b >= self.end() {
            return Some((a, b)); // whole columns (rows) stay whole
        }
        let (a, b) = if self.count > 0 {
            let to = |v: i32| if v >= self.at { v + self.count } else { v };
            (to(a), to(b).min(self.end()))
        } else {
            let gone = self.at..=self.deleted_end();
            let to = |v: i32| if v >= self.at { v + self.count } else { v };
            (
                if gone.contains(&a) { self.at } else { to(a) },
                if gone.contains(&b) { self.at - 1 } else { to(b) },
            )
        };
        (a <= b).then_some((a, b))
    }

    /// The new place of a cell; `None` when it is deleted or leaves the sheet.
    pub fn cell(&self, row: i32, column: i32) -> Option<(i32, i32)> {
        let (along, across) = self.split(row, column);
        if !self.in_band(across) {
            return Some((row, column));
        }
        self.index(along).map(|v| self.join(v, across))
    }

    /// The new place of a referenced range, corners in any order. One that is
    /// only partly in the band stays.
    pub fn range(&self, r: Rect) -> Option<Rect> {
        let (a, x) = self.split(r.0, r.1);
        let (b, y) = self.split(r.2, r.3);
        if !self.in_band(x) || !self.in_band(y) {
            return Some(r);
        }
        let (lo, hi) = self.span(a.min(b), a.max(b))?;
        let (a, b) = if a <= b { (lo, hi) } else { (hi, lo) };
        let ((r0, c0), (r1, c1)) = (self.join(a, x), self.join(b, y));
        Some((r0, c0, r1, c1))
    }

    /// The new area of something that belongs to the cells of `r` (a format, a
    /// validation, a conditional format): the part in the band goes with its
    /// cells, the rest stays, so it can come apart in up to three.
    pub fn carry(&self, r: Rect) -> Vec<Rect> {
        let (a, x) = self.split(r.0, r.1);
        let (b, y) = self.split(r.2, r.3);
        if b < self.at || y < self.first || x > self.last || self.span(a, b) == Some((a, b)) {
            return vec![r];
        }
        let rect = |(a, b): (i32, i32), x: i32, y: i32| {
            let ((r0, c0), (r1, c1)) = (self.join(a, x), self.join(b, y));
            (r0, c0, r1, c1)
        };
        let mut out = Vec::new();
        if x < self.first {
            out.push(rect((a, b), x, self.first - 1));
        }
        if let Some(span) = self.span(a, b) {
            out.push(rect(span, x.max(self.first), y.min(self.last)));
        }
        if y > self.last {
            out.push(rect((a, b), self.last + 1, y));
        }
        out
    }

    /// Whether `r` lies in the band, so that its cells can only move together
    /// across it.
    pub fn covers(&self, r: Rect) -> bool {
        let (x, y) = (self.split(r.0, r.1).1, self.split(r.2, r.3).1);
        self.in_band(x) && self.in_band(y)
    }

    /// Whether the shift moves, deletes or tears any cell of `r`.
    pub fn touches(&self, r: Rect) -> bool {
        let (_, x) = self.split(r.0, r.1);
        let (b, y) = self.split(r.2, r.3);
        b >= self.at && y >= self.first && x <= self.last
    }

    /// Whether the shift would tear the block `r` apart: some of its cells
    /// move or go and the others do not.
    pub fn splits(&self, r: Rect) -> bool {
        let (a, b) = (self.split(r.0, r.1).0, self.split(r.2, r.3).0);
        let gone = self.deleted_end();
        self.touches(r) && !(self.covers(r) && a >= self.at && (a > gone || b <= gone))
    }

    /// Where the cell now at (`row`, `column`) was before the shift.
    pub fn origin(&self, row: i32, column: i32) -> (i32, i32) {
        let (along, across) = self.split(row, column);
        if self.in_band(across) && along >= self.at + self.count.max(0) {
            self.join(along - self.count, across)
        } else {
            (row, column)
        }
    }

    /// The rows (or columns) of the cells that go: the deleted ones, or those
    /// that an insertion pushes off the sheet.
    fn leaving(&self) -> std::ops::RangeInclusive<i32> {
        if self.count > 0 {
            (self.end() - self.count + 1).max(self.at)..=self.end()
        } else {
            self.at..=self.deleted_end()
        }
    }

    /// The area the shift takes away (deletion) or pushes off the sheet (insertion).
    pub fn leaving_area(&self) -> Rect {
        let l = self.leaving();
        let ((r0, c0), (r1, c1)) = (self.join(*l.start(), self.first), self.join(*l.end(), self.last));
        (r0, c0, r1, c1)
    }
}

impl Model<'_> {
    /// The cells of an area that hold something or have a format. The spills
    /// of dynamic arrays are worked out again, so only their format is kept.
    fn cells_of_area(&self, sheet: u32, (r0, c0, r1, c1): Rect) -> Result<Vec<(i32, i32, Cell)>, String> {
        let data = &self.workbook.worksheet(sheet)?.sheet_data;
        let mut out = Vec::new();
        for r in data.rows().into_iter().filter(|r| (r0..=r1).contains(r)) {
            for (c, cell) in data.cells_in_row_between(r, c0, c1) {
                let dynamic = matches!(&*cell, Cell::SpillCell { a, .. }
                    if !matches!(data.cell(a.0, a.1).as_deref(), Some(Cell::ArrayFormula { kind: ArrayKind::Cse, .. })));
                let cell = if dynamic { Cell::EmptyCell { s: cell.get_style() } } else { cell.into_owned() };
                out.push((r, c, cell));
            }
        }
        Ok(out)
    }

    /// The areas of the array formulas and spills on a sheet.
    pub fn areas_of_arrays(&self, sheet: u32) -> Result<Vec<Rect>, String> {
        let data = &self.workbook.worksheet(sheet)?.sheet_data;
        Ok(data
            .cells()
            .filter_map(|(r, c, cell)| match &*cell {
                Cell::ArrayFormula { r: (width, height), .. } => Some((r, c, r + height - 1, c + width - 1)),
                _ => None,
            })
            .collect())
    }

    /// Moves the cells, links, merged cells and conditional formats of a sheet
    /// and the references to them everywhere. The caller has checked that no
    /// array formula or merged cell comes apart. Returns the formulas that the
    /// inverse shift does not bring back.
    pub(crate) fn shift_cells(&mut self, sheet: u32, shift: &CellShift) -> Result<Vec<FormulaBefore>, String> {
        self.reset_dynamic_array_spills(sheet)?;
        // Out of the way of `move_cell`, which does not write in covered cells.
        let merged = std::mem::take(&mut self.workbook.worksheet_mut(sheet)?.merged_cells);
        self.move_band(sheet, shift)?;
        let worksheet = self.workbook.worksheet_mut(sheet)?;
        worksheet.merged_cells = merged;
        crate::actions::displace_merged_cells(worksheet, |r0, c0, r1, c1| shift.range((r0, c0, r1, c1)));
        crate::actions::displace_links(worksheet, |r, c| shift.cell(r, c));
        self.displace_references(sheet, shift)
    }
}

impl UserModel<'_> {
    /// Inserts (blank) or deletes cells; the others of their columns or rows
    /// make room or close up. One undo step. New cells take the format of the
    /// cells before them (above or to the left), as in Excel, or with
    /// `like_next` of the cells they push away.
    pub fn shift_cells(&mut self, sheet: u32, shift: CellShift, like_next: bool) -> Result<(), String> {
        let last = if shift.columns { LAST_ROW } else { LAST_COLUMN };
        if shift.count == 0
            || shift.at < 1
            || shift.at + shift.count.abs() - 1 > shift.end()
            || shift.first < 1
            || shift.last < shift.first
            || shift.last > last
        {
            return Err("Invalid range".to_string());
        }
        if self.model.areas_of_arrays(sheet)?.into_iter().any(|r| shift.splits(r)) {
            return Err("Cannot shift cells because that would break an array formula".to_string());
        }
        let merged = self.model.get_merged_cells(sheet)?;
        if merged.iter().any(|m| shift.splits((m.row, m.column, m.last_row(), m.last_column()))) {
            return Err("Cannot shift cells because that would split a merged cell".to_string());
        }
        let gone = self.model.cells_of_area(sheet, shift.leaving_area())?;
        if shift.count > 0 && gone.iter().any(|(_, _, c)| !matches!(c, Cell::EmptyCell { .. })) {
            return Err("Cannot shift cells because that would push cells off the sheet".to_string());
        }
        let before = self.model.structure(sheet)?;
        let formulas = self.model.shift_cells(sheet, &shift)?;
        let styled = if shift.count > 0 { self.model.style_new_cells(sheet, &shift, like_next)? } else { Vec::new() };
        let mut diff_list = Vec::from_iter(self.structure_diff(before, formulas));
        diff_list.push(Diff::ShiftCells { sheet, shift, gone, styled });
        self.push_diff_list(diff_list);
        self.evaluate_if_not_paused();
        Ok(())
    }
}

impl Model<'_> {
    /// Formats the new cells like those just before (or after) them.
    fn style_new_cells(&mut self, sheet: u32, shift: &CellShift, like_next: bool) -> Result<Vec<(i32, i32, Cell)>, String> {
        let from = if like_next { shift.at + shift.count } else { shift.at - 1 };
        if !(1..=shift.end()).contains(&from) {
            return Ok(Vec::new());
        }
        let ((r0, c0), (r1, c1)) = (shift.join(from, shift.first), shift.join(from, shift.last));
        let mut out = Vec::new();
        for (r, c, cell) in self.cells_of_area(sheet, (r0, c0, r1, c1))? {
            let s = cell.get_style();
            if s == 0 || self.workbook.styles.style_is_quote_prefix(s) {
                continue;
            }
            let (_, across) = shift.split(r, c);
            for along in shift.at..shift.at + shift.count {
                let (row, column) = shift.join(along, across);
                out.push((row, column, Cell::EmptyCell { s }));
            }
        }
        self.put_cells(sheet, out.iter().map(|(r, c, cell)| (*r, *c, Some(cell.clone()))))?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOWN: CellShift = CellShift { columns: false, at: 5, count: 2, first: 2, last: 4 };
    const UP: CellShift = CellShift { columns: false, at: 5, count: -2, first: 2, last: 4 };

    #[test]
    fn ranges_grow_shrink_move_or_stay() {
        assert_eq!(DOWN.range((1, 2, 9, 3)), Some((1, 2, 11, 3)));
        assert_eq!(DOWN.range((5, 2, 9, 3)), Some((7, 2, 11, 3)));
        assert_eq!(DOWN.range((1, 2, 4, 3)), Some((1, 2, 4, 3)));
        assert_eq!(DOWN.range((1, 1, 9, 3)), Some((1, 1, 9, 3)));
        assert_eq!(DOWN.range((1, 2, LAST_ROW, 2)), Some((1, 2, LAST_ROW, 2)));
        assert_eq!(DOWN.range((2, 2, LAST_ROW, 2)), Some((2, 2, LAST_ROW, 2)));
        assert_eq!(UP.range((1, 2, 9, 3)), Some((1, 2, 7, 3)));
        assert_eq!(UP.range((6, 2, 9, 3)), Some((5, 2, 7, 3)));
        assert_eq!(UP.range((2, 2, 5, 3)), Some((2, 2, 4, 3)));
        assert_eq!(UP.range((5, 2, 6, 3)), None);
        assert_eq!(UP.range((9, 3, 1, 2)), Some((7, 3, 1, 2)));
        assert_eq!(UP.range((5, 2, 6, 5)), Some((5, 2, 6, 5)));
        assert_eq!(UP.cell(6, 3), None);
        assert_eq!(DOWN.cell(LAST_ROW, 3), None);
        assert_eq!(DOWN.cell(LAST_ROW, 5), Some((LAST_ROW, 5)));
    }

    #[test]
    fn formats_come_apart_and_blocks_do_not() {
        assert_eq!(DOWN.carry((1, 1, 9, 9)), [(1, 1, 9, 1), (1, 2, 11, 4), (1, 5, 9, 9)]);
        assert_eq!(DOWN.carry((1, 1, 4, 9)), [(1, 1, 4, 9)]);
        assert_eq!(UP.carry((5, 3, 6, 9)), [(5, 5, 6, 9)]);
        assert!(DOWN.splits((4, 2, 5, 2)));
        assert!(DOWN.splits((7, 1, 7, 2)));
        assert!(!DOWN.splits((5, 2, 6, 4)));
        assert!(!DOWN.splits((1, 1, 4, 9)));
        assert!(UP.splits((6, 2, 7, 2)));
        assert!(!UP.splits((5, 2, 6, 2)));
        assert!(!UP.splits((7, 2, 9, 2)));
    }
}
