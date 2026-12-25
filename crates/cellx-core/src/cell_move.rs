//! 셀 삽입·삭제: cells are inserted or deleted and the others of their
//! columns or rows move to make room or close up (홈 → 삽입/삭제 → 셀), 복사한
//! 셀 삽입 and 잘라낸 셀 삽입, and rows and columns of a table.
//!
//! Where cells and references go is worked out by [`CellShift`], for whole rows
//! and columns too. What cannot come apart (merged cells, tables, arrays, pivot
//! tables) makes the whole edit fail before anything changes.

use ironcalc_base::types::{Cell, TableColumn};
use ironcalc_base::CellShift;
use serde::Deserialize;

use crate::datatools::sqref_parts;
use crate::error::{CellxError, Result};
use crate::multi_range::{LineEdit, MULTI_REFUSED};
use crate::objects::range_a1;
use crate::refs::{self, Axis};
use crate::sheetopts::{TableView, PROTECTED};
use crate::workbook::{CellRange, RecalcStats, Workbook};

/// Every range moves cells and rereads all formulas.
const MAX_RANGES: usize = 200;

/// The choice in Excel's 삽입 and 삭제 dialogs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShiftHow {
    /// 셀을 오른쪽으로 밀기 / 왼쪽으로 밀기
    Horizontal,
    /// 셀을 아래로 밀기 / 위로 밀기
    Vertical,
    /// 행 전체
    Rows,
    /// 열 전체
    Columns,
}

/// 표 행 삽입, 표 열 삽입 and their deletion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TableEdit {
    /// 위쪽에 표 행 삽입 / 왼쪽에 표 열 삽입
    InsertBefore,
    /// 아래쪽에 표 행 삽입 / 오른쪽에 표 열 삽입
    InsertAfter,
    Delete,
}

fn refused(why: &str) -> CellxError {
    CellxError::Calc(why.into())
}

const OFF_SHEET: &str = "비어 있지 않은 셀이 시트 끝을 벗어나게 되어 셀을 삽입할 수 없습니다. 끝쪽의 셀을 비우거나 다른 곳에 삽입하세요.";

impl CellRange {
    fn rect(self) -> (i32, i32, i32, i32) {
        let r = self.normalized();
        (r.r0, r.c0, r.r1, r.c1)
    }

    fn of((r0, c0, r1, c1): (i32, i32, i32, i32)) -> CellRange {
        CellRange { r0, c0, r1, c1 }
    }

    /// Where a reference to the range points after `shift`; `None`: `#REF!`.
    pub(crate) fn shifted(self, shift: &CellShift) -> Option<CellRange> {
        shift.range(self.rect()).map(CellRange::of)
    }

    /// Where something that belongs to the cells of the range is after `shift`.
    pub(crate) fn carried(self, shift: &CellShift) -> Vec<CellRange> {
        shift.carry(self.rect()).into_iter().map(CellRange::of).collect()
    }
}

impl Workbook {
    /// 홈 → 삽입 → 셀 삽입 (Ctrl+Shift+'+') and 삭제 → 셀 삭제 (Ctrl+'-') for the
    /// selected ranges.
    pub fn move_cells(&mut self, sheet: u32, ranges: &[CellRange], insert: bool, how: ShiftHow) -> Result<RecalcStats> {
        let columns = match how {
            ShiftHow::Rows | ShiftHow::Columns => {
                let axis = if how == ShiftHow::Rows { Axis::Row } else { Axis::Column };
                return self.edit_lines(sheet, axis, ranges, if insert { LineEdit::Insert } else { LineEdit::Delete });
            }
            ShiftHow::Horizontal => true,
            ShiftHow::Vertical => false,
        };
        if ranges.len() > MAX_RANGES {
            return Err(CellxError::Calc(format!("선택한 범위가 너무 많습니다: {} (최대 {MAX_RANGES})", ranges.len())));
        }
        if ranges.iter().enumerate().any(|(i, a)| ranges[..i].iter().any(|b| a.intersects(b))) {
            return Err(refused("겹친 선택 영역에는 이 작업을 할 수 없습니다."));
        }
        let mut shifts: Vec<CellShift> = ranges.iter().map(|r| CellShift::cells(r.rect(), columns, insert)).collect();
        // From the end, so that earlier places stay valid.
        shifts.sort_by_key(|s| std::cmp::Reverse((s.at, s.first)));
        for s in &shifts {
            self.check_shift(sheet, s, None)?;
        }
        let stats = self.as_one_step(|wb| shifts.iter().try_for_each(|s| wb.shift_one(sheet, s)))?;
        self.clear_clipboard();
        Ok(stats)
    }

    /// One insertion or deletion, whole rows and columns included.
    fn shift_one(&mut self, sheet: u32, shift: &CellShift) -> Result<()> {
        if shift.whole() {
            return match (shift.columns, shift.count > 0) {
                (false, true) => self.insert_rows(sheet, shift.at, shift.count),
                (false, false) => self.delete_rows(sheet, shift.at, -shift.count),
                (true, true) => self.insert_columns(sheet, shift.at, shift.count),
                (true, false) => self.delete_columns(sheet, shift.at, -shift.count),
            }
            .map(drop);
        }
        self.check_shift(sheet, shift, None)?;
        self.shift_unchecked(sheet, shift, false)
    }

    fn shift_unchecked(&mut self, sheet: u32, shift: &CellShift, like_next: bool) -> Result<()> {
        self.drop_slicers_of_deleted_tables(sheet, shift);
        self.um.shift_cells(sheet, *shift, like_next)?;
        self.shift_all(sheet, shift);
        Ok(())
    }

    /// Refuses a shift that Excel does not do, before anything has changed.
    /// The table `own` may grow or shrink (표 행/열 삽입).
    fn check_shift(&self, sheet: u32, shift: &CellShift, own: Option<&str>) -> Result<()> {
        if self.protections.iter().any(|p| p.sheet == sheet) {
            return Err(refused(PROTECTED)); // Excel has no permission for this
        }
        if shift.whole() {
            return Ok(());
        }
        let inserting = shift.count > 0;
        // Pushed off the sheet as a block, though it does not come apart.
        let leaves = |r: CellRange| inserting && shift.touches(r.rect()) && shift.cell(r.r1, r.c1).is_none();
        let model = self.model();
        let merged = model.get_merged_cells(sheet).map_err(CellxError::Calc)?;
        for m in merged {
            let r = CellRange { r0: m.row, c0: m.column, r1: m.last_row(), c1: m.last_column() };
            if shift.splits(r.rect()) {
                return Err(CellxError::Calc(format!("병합된 셀({})의 일부만 이동하게 되어 이 작업을 할 수 없습니다. 병합을 해제하거나 병합된 셀 전체가 들어가게 선택하세요.", range_a1(r))));
            }
            if leaves(r) {
                return Err(refused(OFF_SHEET));
            }
        }
        for r in model.array_areas(sheet).map_err(CellxError::Calc)? {
            if shift.splits(r) {
                return Err(CellxError::Calc(format!("배열 수식의 결과 범위({})의 일부만 이동하게 되어 이 작업을 할 수 없습니다.", range_a1(CellRange::of(r)))));
            }
        }
        for t in self.tables_on(sheet) {
            if own == Some(t.name.as_str()) {
                continue;
            }
            if shift.splits(t.range.rect()) {
                return Err(CellxError::Calc(format!("표 '{}'의 일부만 이동하게 되어 이 작업을 할 수 없습니다. 표 안에서는 표 행이나 표 열을 삽입하거나 삭제하세요.", t.name)));
            }
            if leaves(t.range) {
                return Err(refused(OFF_SHEET));
            }
        }
        for p in self.pivots.iter().filter(|p| p.sheet == sheet) {
            let r = CellRange { r0: p.row, c0: p.col, r1: p.row + p.extent.0.max(1) - 1, c1: p.col + p.extent.1.max(1) - 1 };
            let deleted = !inserting && r.shifted(shift).is_none();
            if deleted || leaves(r) || shift.splits(r.rect()) {
                return Err(refused("피벗 테이블의 일부를 변경하게 되어 이 작업을 할 수 없습니다. 피벗 테이블을 지우려면 피벗 테이블 삭제를 쓰세요."));
            }
        }
        for t in self.data_tables.iter().filter(|t| t.sheet == sheet) {
            if shift.splits(t.range.rect()) {
                return Err(refused("데이터 표의 일부를 변경할 수 없습니다."));
            }
        }
        // The rows a filter hides do not move with the cells.
        let filtered = |r: CellRange| shift.touches(r.rect()) && (r.shifted(shift) != Some(r) || shift.splits(r.rect()));
        if self.filters.iter().any(|f| f.sheet == sheet && !f.columns.is_empty() && filtered(f.range)) {
            return Err(refused("필터링된 범위의 셀을 이동할 수 없습니다. 필터를 지운 뒤 다시 하세요."));
        }
        if inserting {
            let gone = CellRange::of(shift.leaving_area());
            let data = &model.workbook.worksheet(sheet).map_err(CellxError::Calc)?.sheet_data;
            let used = data.rows().into_iter().filter(|r| (gone.r0..=gone.r1).contains(r)).any(|r| {
                data.cells_in_row_between(r, gone.c0, gone.c1).any(|(_, cell)| !matches!(&*cell, Cell::EmptyCell { .. }))
            });
            if used || self.bridges.keys().any(|(s, r, c)| *s == sheet && gone.contains(*r, *c)) {
                return Err(refused(OFF_SHEET));
            }
        }
        Ok(())
    }

    /// Tables whose cells are all deleted go (the engine drops them), and
    /// their slicers with them.
    pub(crate) fn drop_slicers_of_deleted_tables(&mut self, sheet: u32, shift: &CellShift) {
        if self.slicers.is_empty() {
            return;
        }
        for t in self.tables_on(sheet).into_iter().filter(|t| t.range.shifted(shift).is_none()) {
            self.slicers.retain(|s| !s.table.eq_ignore_ascii_case(&t.name));
        }
    }

    /// Validation rules go with their cells, and the cells their formulas read.
    pub(crate) fn shift_validations(&mut self, sheet: u32, shift: &CellShift) {
        let names = self.sheet_names();
        let target = names.get(sheet as usize).cloned().unwrap_or_default();
        self.validations.retain_mut(|v| {
            let old = sqref_parts(&v.range);
            let Some(before) = old.first() else { return true };
            let own = names.get(v.sheet as usize).cloned().unwrap_or_default();
            // A formula is written for the first cell of the rule. If that is
            // deleted, the first one left takes over.
            let mut offset = (0, 0);
            if v.sheet == sheet {
                let new: Vec<CellRange> = old.iter().flat_map(|r| r.carried(shift)).collect();
                let Some(first) = new.first() else { return false };
                let was = shift.origin(first.r0, first.c0);
                offset = (was.0 - before.r0, was.1 - before.c0);
                if new != old {
                    v.range = new.into_iter().map(range_a1).collect::<Vec<_>>().join(" ");
                }
            }
            for f in [&mut v.formula1, &mut v.formula2] {
                let moved = if offset == (0, 0) { f.clone() } else { refs::offset_refs(f, offset.0, offset.1) };
                *f = refs::shift_refs(&moved, &own, &target, shift);
            }
            true
        });
    }

    /// 복사한 셀 삽입, 잘라낸 셀 삽입: the copied cells go in at (`row`, `col`) and
    /// the cells there move right or down.
    ///
    /// Cells cut from the same columns (moving down) or the same rows (moving
    /// right) close up behind them; cut from anywhere else they leave blanks.
    pub fn insert_copied(&mut self, sheet: u32, row: i32, col: i32, right: bool) -> Result<RecalcStats> {
        if self.multi_clipboard.is_some() {
            return Err(refused(MULTI_REFUSED));
        }
        let Some(clip) = &self.clipboard else { return Err(refused("먼저 셀을 복사하거나 잘라내세요.")) };
        let (from, cut) = (clip.clip.sheet(), clip.cut);
        let source = CellRange::of(clip.clip.range()).normalized();
        if cut && self.protections.iter().any(|p| p.sheet == from) {
            return Err(refused(PROTECTED));
        }
        // Whole rows and columns go in as such.
        let rows = source.c0 == 1 && source.c1 == refs::LAST_COL;
        let columns = !rows && source.r0 == 1 && source.r1 == refs::LAST_ROW;
        let (row, col, right) = (if columns { 1 } else { row }, if rows { 1 } else { col }, if rows { false } else { columns || right });
        let target = CellRange { r0: row, c0: col, r1: row + source.r1 - source.r0, c1: col + source.c1 - source.c0 };
        if target.r1 > refs::LAST_ROW || target.c1 > refs::LAST_COL {
            return Err(refused(OFF_SHEET));
        }
        let shift = CellShift::cells(target.rect(), right, true);
        let line = if right { source.r0 == row } else { source.c0 == col };
        if cut && from == sheet && line {
            let (at, first, last) = if right { (col, source.c0, source.c1) } else { (row, source.r0, source.r1) };
            if (first..=last + 1).contains(&at) {
                return Ok(RecalcStats::default()); // already there
            }
        }
        if from == sheet && shift.splits(source.rect()) && shift.covers(source.rect()) {
            return Err(refused("복사한 셀의 가운데에는 삽입할 수 없습니다."));
        }
        if from == sheet && shift.splits(source.rect()) {
            return Err(refused("복사한 셀의 일부만 이동하게 되어 여기에 삽입할 수 없습니다."));
        }
        self.check_shift(sheet, &shift, None)?;
        let stats = self.as_one_step(|wb| {
            wb.shift_one(sheet, &shift)?;
            let source = if from == sheet { source.shifted(&shift).ok_or_else(|| refused(OFF_SHEET))? } else { source };
            wb.copy(from, source, cut)?;
            wb.paste_with(sheet, row, col, "", true)?;
            if cut && from == sheet && line {
                wb.shift_one(sheet, &CellShift::cells(source.rect(), right, false))?;
            }
            wb.select(sheet, target)
        })?;
        self.clear_clipboard();
        Ok(stats)
    }

    /// 표 행/열 삽입 and 삭제 for the selected rows (`rows`) or columns of the
    /// table there: only cells under (or right of) the table move.
    pub fn edit_table_lines(&mut self, sheet: u32, range: CellRange, rows: bool, edit: TableEdit) -> Result<RecalcStats> {
        let sel = range.normalized();
        let t = self.table_at(sheet, sel.r0, sel.c0).ok_or_else(|| refused("표 안의 셀을 선택하세요."))?;
        if !(t.range.contains(sel.r1, sel.c1)) {
            return Err(refused("선택 영역이 표를 벗어납니다. 표 안의 셀만 선택하세요."));
        }
        let (first, last) = (t.range.r0 + t.header as i32, t.range.r1 - t.totals as i32);
        // The rows or columns meant, and the ones there are.
        let (mut a, mut b, lo, hi) = if rows { (sel.r0, sel.r1, first, last) } else { (sel.c0, sel.c1, t.range.c0, t.range.c1) };
        if edit == TableEdit::Delete && (a < lo || b > hi) {
            return Err(refused("표의 머리글 행과 요약 행은 이 명령으로 삭제할 수 없습니다."));
        }
        (a, b) = (a.clamp(lo, hi.max(lo)), b.clamp(lo, hi.max(lo)));
        let n = b - a + 1;
        if edit == TableEdit::Delete && a == lo && b == hi {
            return Err(refused(if rows { "표에는 데이터 행이 하나 이상 있어야 합니다." } else { "표에는 열이 하나 이상 있어야 합니다." }));
        }
        let at = if edit == TableEdit::InsertAfter { b + 1 } else { a };
        let insert = edit != TableEdit::Delete;
        let area = if rows {
            CellRange { r0: at, r1: at + n - 1, c0: t.range.c0, c1: t.range.c1 }
        } else {
            CellRange { r0: t.range.r0, r1: t.range.r1, c0: at, c1: at + n - 1 }
        };
        if area.r1 > refs::LAST_ROW || area.c1 > refs::LAST_COL {
            return Err(refused(OFF_SHEET));
        }
        let shift = CellShift::cells(area.rect(), !rows, insert);
        self.check_shift(sheet, &shift, Some(&t.name))?;
        self.as_one_step(|wb| wb.shift_table_lines(sheet, &t, rows, &shift, at == lo && insert))
    }

    fn shift_table_lines(&mut self, sheet: u32, t: &TableView, rows: bool, shift: &CellShift, at_start: bool) -> Result<()> {
        let (first, last) = (t.range.r0 + t.header as i32, t.range.r1 - t.totals as i32);
        let insert = shift.count > 0;
        // 계산된 열: their formula goes into the new rows.
        let mut formulas = Vec::new();
        if rows && insert {
            for c in t.range.c0..=t.range.c1 {
                if self.calculated_column(sheet, first, last, c) {
                    formulas.push(c);
                }
            }
        }
        let filter = self.filters.iter().position(|f| f.sheet == sheet && f.range.r0 == t.range.r0 && f.range.c0 == t.range.c0);
        // The first row (column) takes its format from the next one, not from the header.
        self.shift_unchecked(sheet, shift, at_start)?;
        let whole = if rows { CellRange { r1: t.range.r1 + shift.count, ..t.range } } else { CellRange { c1: t.range.c1 + shift.count, ..t.range } };
        if let Some(f) = filter.and_then(|i| self.filters.get_mut(i)) {
            f.range = CellRange { r1: whole.r1 - t.totals as i32, ..whole };
        }
        let mut names = Vec::new();
        if let Some(table) = self.model_mut().workbook.tables.get_mut(&t.name) {
            table.reference = range_a1(whole);
            if !rows {
                let i = (shift.at - t.range.c0) as usize;
                if insert {
                    let mut id = table.columns.iter().map(|c| c.id).max().unwrap_or(0);
                    let mut k = 1;
                    for j in 0..shift.count as usize {
                        while table.columns.iter().any(|c| c.name.eq_ignore_ascii_case(&format!("열{k}"))) {
                            k += 1;
                        }
                        id += 1;
                        let name = format!("열{k}");
                        table.columns.insert(i + j, TableColumn { id, name: name.clone(), ..TableColumn::default() });
                        names.push(name);
                    }
                } else {
                    table.columns.drain(i..i + (-shift.count) as usize);
                }
            }
        }
        self.model_mut().restructure(None, None);
        if t.header {
            for (j, name) in names.iter().enumerate() {
                self.write_input(sheet, t.range.r0, shift.at + j as i32, name, true)?;
            }
        }
        // Any other data row has the formula.
        let from = if at_start { shift.at + shift.count } else { shift.at - 1 };
        for c in formulas {
            let formula = self.input(sheet, from, c)?;
            for r in shift.at..shift.at + shift.count {
                self.write_input(sheet, r, c, &refs::offset_refs(&formula, r - from, 0), true)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datatools::{ErrorStyle, Validation, ValidationKind, ValidationOp};
    use crate::extras::ChartKind;
    use crate::sheet_group::GroupEdit;
    use ShiftHow::{Horizontal, Vertical};

    fn area(a1: &str) -> CellRange {
        sqref_parts(a1)[0]
    }

    fn book(cells: &[(&str, &str)]) -> Workbook {
        let mut wb = Workbook::new().unwrap();
        let cells: Vec<(i32, i32, String)> = cells.iter().map(|(a, v)| (area(a).r0, area(a).c0, v.to_string())).collect();
        wb.set_inputs(0, &cells).unwrap();
        wb
    }

    fn at(wb: &Workbook, a1: &str) -> String {
        wb.input(0, area(a1).r0, area(a1).c0).unwrap()
    }

    fn shift(wb: &mut Workbook, a1: &str, insert: bool, how: ShiftHow) -> Result<RecalcStats> {
        wb.move_cells(0, &a1.split(' ').map(area).collect::<Vec<_>>(), insert, how)
    }

    fn rule(formula: &str) -> Validation {
        Validation {
            sheet: 0,
            range: String::new(),
            kind: ValidationKind::List,
            op: ValidationOp::Between,
            formula1: formula.into(),
            formula2: String::new(),
            allow_blank: true,
            in_cell_dropdown: true,
            show_input: false,
            input_title: String::new(),
            input_message: String::new(),
            show_error: true,
            error_style: ErrorStyle::Stop,
            error_title: String::new(),
            error_message: String::new(),
        }
    }

    #[test]
    fn cells_move_and_formulas_follow() {
        let mut wb = book(&[("A1", "1"), ("A2", "2"), ("A3", "3"), ("B1", "=SUM(A1:A3)"), ("B2", "=A2"), ("B3", "=SUM(A1:B1)")]);
        shift(&mut wb, "A2", true, Vertical).unwrap();
        assert_eq!([at(&wb, "A2"), at(&wb, "A3"), at(&wb, "A4")], ["", "2", "3"]);
        assert_eq!([at(&wb, "B1"), at(&wb, "B2"), at(&wb, "B3")], ["=SUM(A1:A4)", "=A3", "=SUM(A1:B1)"]);
        shift(&mut wb, "A3", false, Vertical).unwrap();
        assert_eq!([at(&wb, "B1"), at(&wb, "B2")], ["=SUM(A1:A3)", "=#REF!"]);
        shift(&mut wb, "A1", true, Horizontal).unwrap();
        assert_eq!([at(&wb, "B1"), at(&wb, "C1")], ["1", "=SUM(A1:A3)"]);
        for _ in 0..3 {
            wb.undo().unwrap();
        }
        assert_eq!([at(&wb, "A2"), at(&wb, "B1"), at(&wb, "B2")], ["2", "=SUM(A1:A3)", "=A2"]);
    }

    #[test]
    fn rows_and_columns_use_the_same_rules() {
        let mut wb = book(&[("A1", "1"), ("A2", "2"), ("A3", "3"), ("C1", "=SUM(A2:A3)"), ("D1", "=SUM(A1:A2)")]);
        wb.add_name("합", None, "Sheet1!$A$2:$A$3").unwrap();
        wb.insert_rows(0, 2, 1).unwrap();
        assert_eq!(wb.names()[0].formula.trim_start_matches('='), "Sheet1!$A$3:$A$4");
        wb.delete_rows(0, 3, 1).unwrap();
        assert_eq!([at(&wb, "C1"), at(&wb, "D1")], ["=SUM(A3:A3)", "=SUM(A1:A2)"]);
        assert_eq!(wb.names()[0].formula.trim_start_matches('='), "Sheet1!$A$3:$A$3");
        wb.undo().unwrap();
        wb.undo().unwrap();
        assert_eq!([at(&wb, "C1"), at(&wb, "D1")], ["=SUM(A2:A3)", "=SUM(A1:A2)"]);
        assert_eq!(wb.names()[0].formula.trim_start_matches('='), "Sheet1!$A$2:$A$3");
    }

    #[test]
    fn several_ranges_at_once() {
        let mut wb = book(&[("A1", "1"), ("A2", "2"), ("A3", "3"), ("A4", "4")]);
        shift(&mut wb, "A1 A3", false, Vertical).unwrap();
        assert_eq!([at(&wb, "A1"), at(&wb, "A2"), at(&wb, "A3")], ["2", "4", ""]);
        wb.undo().unwrap();
        shift(&mut wb, "A2 A4", true, Vertical).unwrap();
        assert_eq!([at(&wb, "A1"), at(&wb, "A3"), at(&wb, "A4"), at(&wb, "A6")], ["1", "2", "3", "4"]);
        wb.undo().unwrap();
        assert!(shift(&mut wb, "A1:A2 A2", false, Vertical).is_err());
        shift(&mut wb, "A2", true, ShiftHow::Rows).unwrap();
        assert_eq!([at(&wb, "A2"), at(&wb, "A3")], ["", "2"]);
    }

    #[test]
    fn what_lies_on_the_cells_goes_with_them() {
        let mut wb = book(&[("A1", "값"), ("A2", "2"), ("A3", "3"), ("A4", "4"), ("C2", "5"), ("C3", "6")]);
        wb.add_name("원본", None, "Sheet1!$A$2:$A$4").unwrap();
        wb.set_validation(0, area("A2:C4"), rule("$C$2:$C$3")).unwrap();
        wb.set_memo(0, 3, 1, Some("메모")).unwrap();
        wb.set_link(0, 4, 1, "https://example.com", false, None).unwrap();
        wb.add_watches(0, area("A3")).unwrap();
        wb.set_locked(0, area("A3:B3"), false).unwrap();
        wb.add_sparklines(0, crate::sparklines::SparkKind::Line, "A2:A4", area("E2")).unwrap();
        let chart = wb.add_chart(0, ChartKind::Column, area("A1:A4")).unwrap();
        let mut page = wb.page_setup(0);
        page.print_area = Some(area("A1:A4"));
        wb.set_page_setup(page).unwrap();
        wb.set_style(0, area("A2"), "font.b", "true").unwrap();
        let before = (wb.validations(0), wb.memos(0).unwrap().len(), wb.watches.clone(), wb.unlocked.clone(), wb.charts.clone(), wb.sparklines.clone(), wb.names());

        shift(&mut wb, "A3", true, Vertical).unwrap();
        assert_eq!(wb.names()[0].formula.trim_start_matches('='), "Sheet1!$A$2:$A$5");
        assert_eq!(wb.validations(0)[0].range, "A2:A5 B2:C4");
        assert_eq!(wb.validations(0)[0].formula1, "$C$2:$C$3");
        assert_eq!(wb.memos(0).unwrap()[0].row, 4);
        assert!(wb.link_at(0, 5, 1).unwrap().is_some() && wb.link_at(0, 4, 1).unwrap().is_none());
        assert_eq!((wb.watches[0].row, wb.watches[0].col), (4, 1));
        assert!(!wb.is_locked(0, 4, 1) && wb.is_locked(0, 3, 1) && !wb.is_locked(0, 3, 2) && wb.is_locked(0, 4, 2));
        assert_eq!(wb.sparkline_groups(0)[0].items[0].range, "Sheet1!A2:A5");
        assert!(wb.charts[0].range.ends_with("A1:A5"), "{}", wb.charts[0].range);
        assert_eq!((wb.charts[0].anchor.row, wb.charts[0].anchor.col), (chart.anchor.row, chart.anchor.col));
        assert_eq!(wb.page_setup(0).print_area, Some(area("A1:A5")));
        // The new cell looks like the one above it.
        assert!(wb.model().get_style_for_cell(0, 3, 1).unwrap().font.b);

        wb.undo().unwrap();
        let after = (wb.validations(0), wb.memos(0).unwrap().len(), wb.watches.clone(), wb.unlocked.clone(), wb.charts.clone(), wb.sparklines.clone(), wb.names());
        assert_eq!(format!("{before:?}"), format!("{after:?}"));
        shift(&mut wb, "C2", false, Vertical).unwrap();
        assert_eq!(wb.validations(0)[0].formula1, "$C$2:$C$2");
    }

    #[test]
    fn conditional_formats_come_apart() {
        use ironcalc_base::cf_types::{CfRuleInput, Dxf};
        let mut wb = book(&[("A1", "1"), ("B1", "2")]);
        let format = CfRuleInput::Formula { formula: "=A1>$D$1".into(), format: Dxf::default(), stop_if_true: false };
        wb.add_conditional_format(0, area("A1:C5"), format).unwrap();
        let shown = |wb: &Workbook| format!("{:?}", wb.model().workbook.worksheets[0].conditional_formatting);
        let before = shown(&wb);
        shift(&mut wb, "B2", true, Vertical).unwrap();
        assert!(shown(&wb).contains("A1:A5 B1:B6 C1:C5"), "{}", shown(&wb));
        assert!(shown(&wb).contains("A1>$D$1"));
        shift(&mut wb, "A1", false, Vertical).unwrap();
        assert!(shown(&wb).contains("A1:A4 B1:B6 C1:C5") && shown(&wb).contains("A1>$D$1"), "{}", shown(&wb));
        shift(&mut wb, "D1", true, Horizontal).unwrap();
        assert!(shown(&wb).contains("A1>$E$1"), "{}", shown(&wb));
        for _ in 0..3 {
            wb.undo().unwrap();
        }
        assert_eq!(shown(&wb), before);
    }

    #[test]
    fn nothing_comes_apart() {
        let mut wb = book(&[("A1", "a"), ("B1", "b"), ("A2", "1"), ("B2", "2"), ("D5", "합친 셀"), ("G11", "=SEQUENCE(3)"), ("A1048576", "끝")]);
        wb.create_table(0, area("A1:B2"), true, "TableStyleMedium2").unwrap();
        wb.merge(0, area("D5:E6"), false).unwrap();
        for (cells, insert, how, why) in [
            ("A2", true, Vertical, "표"),
            ("A1", false, Horizontal, "표"),
            ("D1", true, Vertical, "병합"),
            ("D5", true, Horizontal, "병합"),
            ("D6:E6", false, Vertical, "병합"),
            ("G12", true, Vertical, "배열"),
            ("F11", true, Horizontal, "배열"),
            ("A5", true, Vertical, "시트 끝"),
        ] {
            let e = shift(&mut wb, cells, insert, how).unwrap_err().to_string();
            assert!(e.contains(why), "{cells}: {e}");
        }
        assert_eq!((at(&wb, "D5"), at(&wb, "A1048576")), ("합친 셀".to_string(), "끝".to_string()));
        // As a whole they move.
        shift(&mut wb, "A1:B1", true, Horizontal).unwrap_err();
        shift(&mut wb, "A1:B2", true, Horizontal).unwrap();
        assert_eq!(wb.tables_on(0)[0].range, area("C1:D2"));
        shift(&mut wb, "D3:E3", true, Vertical).unwrap();
        assert_eq!(at(&wb, "D6"), "합친 셀");
        shift(&mut wb, "G11:G13", false, Horizontal).unwrap();
        wb.undo().unwrap();
        wb.undo().unwrap();
        wb.undo().unwrap();
        assert_eq!((wb.tables_on(0)[0].range, at(&wb, "D5")), (area("A1:B2"), "합친 셀".to_string()));
        wb.protect_sheet(0, None, Default::default()).unwrap();
        assert!(shift(&mut wb, "J1", true, Vertical).is_err());
    }

    #[test]
    fn a_deleted_table_goes_and_comes_back() {
        let mut wb = book(&[("A1", "값"), ("A2", "1"), ("A3", "2"), ("A4", "밑")]);
        wb.create_table(0, area("A1:A3"), true, "TableStyleMedium2").unwrap();
        wb.set_input(0, 1, 3, "=SUM(표1[값])").unwrap();
        shift(&mut wb, "A1:A3", false, Vertical).unwrap();
        assert!(wb.tables_on(0).is_empty());
        assert_eq!([at(&wb, "A1"), at(&wb, "C1")], ["밑", "=SUM(#REF!)"]);
        wb.undo().unwrap();
        assert_eq!((wb.tables_on(0).len(), at(&wb, "C1")), (1, "=SUM(표1[값])".to_string()));
        assert_eq!(wb.model().get_formatted_cell_value(0, 1, 3).unwrap(), "3");
        wb.redo().unwrap();
        assert_eq!((wb.tables_on(0).len(), at(&wb, "C1")), (0, "=SUM(#REF!)".to_string()));
    }

    #[test]
    fn table_rows_and_columns() {
        let mut wb = book(&[("A1", "수량"), ("B1", "두배"), ("A2", "1"), ("A3", "2"), ("B2", "=A2*2"), ("B3", "=A3*2"), ("A5", "밑"), ("C2", "옆"), ("E1", "=1")]);
        wb.create_table(0, area("A1:B3"), true, "TableStyleMedium2").unwrap();
        wb.set_input(0, 1, 5, "=SUM(표1[수량])").unwrap();
        wb.edit_table_lines(0, area("A2"), true, TableEdit::InsertBefore).unwrap();
        assert_eq!(wb.tables_on(0)[0].range, area("A1:B4"));
        assert_eq!([at(&wb, "A2"), at(&wb, "B2"), at(&wb, "A3"), at(&wb, "A6"), at(&wb, "C2")], ["", "=A2*2", "1", "밑", "옆"]);
        wb.edit_table_lines(0, area("A4"), true, TableEdit::InsertAfter).unwrap();
        wb.set_input(0, 2, 1, "10").unwrap();
        wb.set_input(0, 5, 1, "20").unwrap();
        assert_eq!(wb.model().get_formatted_cell_value(0, 1, 5).unwrap(), "33");
        assert_eq!((wb.tables_on(0)[0].range, at(&wb, "B5")), (area("A1:B5"), "=A5*2".to_string()));
        wb.edit_table_lines(0, area("A3"), false, TableEdit::InsertBefore).unwrap();
        assert_eq!(wb.tables_on(0)[0].columns, ["열1", "수량", "두배"]);
        assert_eq!([at(&wb, "A1"), at(&wb, "B1"), at(&wb, "D2"), at(&wb, "F1")], ["열1", "수량", "옆", "=SUM(표1[수량])"]);
        assert_eq!(wb.model().get_formatted_cell_value(0, 1, 6).unwrap(), "33");
        wb.edit_table_lines(0, area("B3"), false, TableEdit::Delete).unwrap();
        assert_eq!((at(&wb, "E1"), wb.tables_on(0)[0].columns.join(",")), ("=SUM(#REF!)".to_string(), "열1,두배".to_string()));
        assert!(wb.edit_table_lines(0, area("A2:A5"), true, TableEdit::Delete).is_err());
        assert!(wb.edit_table_lines(0, area("A1"), true, TableEdit::Delete).is_err());
        for _ in 0..6 {
            wb.undo().unwrap();
        }
        assert_eq!((wb.tables_on(0)[0].range, at(&wb, "E1"), at(&wb, "A5")), (area("A1:B3"), "=SUM(표1[수량])".to_string(), "밑".to_string()));
        assert_eq!(wb.model().get_formatted_cell_value(0, 1, 5).unwrap(), "3");
    }

    #[test]
    fn copied_and_cut_cells_go_in_between() {
        let mut wb = book(&[("A1", "1"), ("A2", "2"), ("A3", "3"), ("A4", "4"), ("B1", "=A4"), ("B2", "=SUM(A1:A4)")]);
        assert!(wb.insert_copied(0, 1, 1, false).is_err());
        wb.copy(0, area("A4"), true).unwrap();
        wb.insert_copied(0, 2, 1, false).unwrap();
        assert_eq!([at(&wb, "A1"), at(&wb, "A2"), at(&wb, "A3"), at(&wb, "A4"), at(&wb, "A5")], ["1", "4", "2", "3", ""]);
        assert_eq!([at(&wb, "B1"), at(&wb, "B2")], ["=A2", "=SUM(A1:A4)"]);
        wb.undo().unwrap();
        assert_eq!([at(&wb, "A2"), at(&wb, "A4"), at(&wb, "B1")], ["2", "4", "=A4"]);
        // Down past its own place.
        wb.copy(0, area("A1"), true).unwrap();
        wb.insert_copied(0, 4, 1, false).unwrap();
        assert_eq!([at(&wb, "A1"), at(&wb, "A2"), at(&wb, "A3"), at(&wb, "A4")], ["2", "3", "1", "4"]);
        wb.undo().unwrap();
        wb.copy(0, area("B1:B2"), false).unwrap();
        wb.insert_copied(0, 2, 2, false).unwrap_err();
        wb.insert_copied(0, 3, 2, false).unwrap();
        assert_eq!([at(&wb, "B1"), at(&wb, "B2"), at(&wb, "B3"), at(&wb, "B4")], ["=A4", "=SUM(A1:A4)", "=A6", "=SUM(A3:A6)"]);
        wb.undo().unwrap();
        wb.copy(0, area("A2"), false).unwrap();
        wb.insert_copied(0, 1, 2, true).unwrap();
        assert_eq!([at(&wb, "B1"), at(&wb, "C1"), at(&wb, "B2")], ["2", "=A4", "=SUM(A1:A4)"]);
    }

    #[test]
    fn a_group_moves_together_or_not_at_all() {
        let mut wb = book(&[("A1", "1"), ("A2", "2")]);
        wb.add_sheet().unwrap();
        wb.set_input(1, 2, 1, "둘").unwrap();
        let edit = GroupEdit::MoveCells { ranges: vec![area("A2")], insert: true, how: Vertical };
        wb.group_edit(&[0, 1], 0, &edit).unwrap();
        assert_eq!((at(&wb, "A3"), wb.input(1, 3, 1).unwrap()), ("2".into(), "둘".into()));
        wb.undo().unwrap();
        wb.merge(1, area("A3:B3"), false).unwrap();
        assert!(wb.group_edit(&[0, 1], 0, &edit).is_err());
        assert_eq!((at(&wb, "A2"), wb.input(1, 2, 1).unwrap()), ("2".into(), "둘".into()));
    }

    #[test]
    fn filters_and_scenarios() {
        let mut wb = book(&[("A1", "값"), ("A2", "1"), ("A3", "2"), ("B3", "2")]);
        wb.toggle_auto_filter(0, area("A1:A3")).unwrap();
        wb.scenarios.push(crate::whatif::Scenario { sheet: 0, name: "안".into(), comment: String::new(), cells: vec![(3, 1, "9".into())] });
        shift(&mut wb, "A3", true, Vertical).unwrap();
        assert_eq!(wb.auto_filter(0).unwrap().range, area("A1:A4"));
        assert_eq!(wb.scenarios[0].cells[0].0, 4);
        wb.set_filter_column(0, serde_json::from_value(serde_json::json!({"col": 1, "values": ["1"], "conditions": []})).unwrap()).unwrap();
        assert!(shift(&mut wb, "A2", true, Vertical).unwrap_err().to_string().contains("필터"));
        shift(&mut wb, "B3", true, Vertical).unwrap();
        assert_eq!(at(&wb, "B4"), "2");
    }
}
