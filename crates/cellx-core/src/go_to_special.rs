//! 이동 옵션 (Go To Special): the cells of a sheet that are of one kind, as rectangles.

use ironcalc_base::types::{Cell, FormulaValue, SpillValue};
use serde::{Deserialize, Serialize};

use crate::datatools::sqref_parts;
use crate::multi_range::RangeSet;
use crate::refs::{LAST_COL, LAST_ROW};
use crate::workbook::{CellRange, Workbook};
use crate::Result;

/// More separate ranges than this are not returned: a selection that broken
/// up is slow to draw and to edit, and no use to a person.
pub const MAX_RANGES: usize = 8192;

/// The value types ticked under 상수 and 수식.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ValueKinds {
    pub numbers: bool,
    pub text: bool,
    pub logicals: bool,
    pub errors: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GoToKind {
    /// 메모
    Comments,
    Constants { values: ValueKinds },
    Formulas { values: ValueKinds },
    Blanks,
    CurrentRegion,
    LastCell,
    VisibleCells,
    /// `same`: only the rules that apply to the active cell.
    ConditionalFormats { same: bool },
    Validation { same: bool },
    /// Cells on this sheet the active cell's formula reads directly.
    Precedents,
    /// Formulas on this sheet that read the active cell directly.
    Dependents,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct GoToResult {
    /// Disjoint, top to bottom. Empty when nothing was found or `too_many`.
    pub ranges: Vec<CellRange>,
    pub cells: i64,
    /// More than [`MAX_RANGES`] separate ranges.
    pub too_many: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum ValueType {
    Number,
    Text,
    Logical,
    Error,
}

impl ValueKinds {
    fn has(self, t: ValueType) -> bool {
        match t {
            ValueType::Number => self.numbers,
            ValueType::Text => self.text,
            ValueType::Logical => self.logicals,
            ValueType::Error => self.errors,
        }
    }
}

/// Whether a stored cell holds a formula, and the type of its value; `None` for an empty cell.
fn classify(cell: &Cell) -> Option<(bool, ValueType)> {
    let of_formula = |v: &FormulaValue| match v {
        FormulaValue::Boolean(_) => ValueType::Logical,
        FormulaValue::Number(_) | FormulaValue::Unevaluated => ValueType::Number,
        FormulaValue::Text(_) => ValueType::Text,
        FormulaValue::Error { .. } => ValueType::Error,
    };
    Some(match cell {
        Cell::EmptyCell { .. } => return None,
        Cell::BooleanCell { .. } => (false, ValueType::Logical),
        Cell::NumberCell { .. } => (false, ValueType::Number),
        Cell::ErrorCell { .. } => (false, ValueType::Error),
        Cell::SharedString { .. } => (false, ValueType::Text),
        Cell::CellFormula { v, .. } | Cell::ArrayFormula { v, .. } => (true, of_formula(v)),
        // The rest of an array: it belongs to the formula that filled it.
        Cell::SpillCell { v, .. } => (
            true,
            match v {
                SpillValue::Boolean(_) => ValueType::Logical,
                SpillValue::Number(_) => ValueType::Number,
                SpillValue::Text(_) => ValueType::Text,
                SpillValue::Error(_) => ValueType::Error,
            },
        ),
    })
}

/// Joins column spans that repeat on consecutive rows into rectangles.
struct Rectangles {
    /// Spans of the last row seen, with the row they began on.
    open: Vec<(i32, i32, i32)>,
    last_row: i32,
    out: Vec<CellRange>,
    cells: i64,
    too_many: bool,
}

impl Rectangles {
    fn new() -> Self {
        Rectangles { open: Vec::new(), last_row: 0, out: Vec::new(), cells: 0, too_many: false }
    }

    /// Adds rows `r0..=r1`, below everything added before, that all have the
    /// same `spans` (sorted, disjoint). False once there are too many ranges.
    fn rows(&mut self, r0: i32, r1: i32, spans: &[(i32, i32)]) -> bool {
        let follows = r0 == self.last_row + 1;
        let same = follows && self.open.len() == spans.len() && self.open.iter().zip(spans).all(|(o, s)| (o.0, o.1) == *s);
        if !same {
            let old = std::mem::take(&mut self.open);
            let mut kept = old.iter().peekable();
            for &(a, b) in spans {
                while let Some(o) = kept.next_if(|o| o.0 < a) {
                    self.close(*o);
                }
                match kept.next_if(|o| follows && (o.0, o.1) == (a, b)) {
                    Some(o) => self.open.push(*o),
                    None => self.open.push((a, b, r0)),
                }
            }
            for o in kept {
                self.close(*o);
            }
        }
        self.last_row = r1;
        self.cells += (r1 - r0 + 1) as i64 * spans.iter().map(|(a, b)| (b - a + 1) as i64).sum::<i64>();
        self.too_many = self.out.len() + self.open.len() > MAX_RANGES;
        !self.too_many
    }

    fn close(&mut self, (c0, c1, r0): (i32, i32, i32)) {
        self.out.push(CellRange { r0, c0, r1: self.last_row, c1 });
    }

    fn finish(mut self) -> GoToResult {
        if self.too_many {
            return GoToResult { too_many: true, ..Default::default() };
        }
        for o in std::mem::take(&mut self.open) {
            self.close(o);
        }
        self.out.sort_by_key(|r| (r.r0, r.c0));
        GoToResult { ranges: self.out, cells: self.cells, too_many: false }
    }
}

/// Rectangles of cells given one by one in row order.
fn from_cells(cells: impl Iterator<Item = (i32, i32)>) -> GoToResult {
    let mut rects = Rectangles::new();
    let mut row = 0;
    let mut spans: Vec<(i32, i32)> = Vec::new();
    for (r, c) in cells {
        if r != row {
            if !spans.is_empty() && !rects.rows(row, row, &spans) {
                return rects.finish();
            }
            row = r;
            spans.clear();
        }
        match spans.last_mut() {
            Some(s) if c <= s.1 + 1 => s.1 = s.1.max(c),
            _ => spans.push((c, c)),
        }
    }
    if !spans.is_empty() {
        rects.rows(row, row, &spans);
    }
    rects.finish()
}

fn from_set(set: &RangeSet) -> GoToResult {
    let mut rects = Rectangles::new();
    for (a, b, spans) in set.bands() {
        if !rects.rows(*a, *b, spans) {
            break;
        }
    }
    rects.finish()
}

/// What `taken` (sorted, may overlap) leaves of `spans`.
fn subtract_spans(spans: &[(i32, i32)], taken: &[(i32, i32)], out: &mut Vec<(i32, i32)>) {
    out.clear();
    for &(a, b) in spans {
        let mut from = a;
        for &(x, y) in taken.iter().filter(|(x, y)| *y >= a && *x <= b) {
            if x > from {
                out.push((from, x - 1));
            }
            from = from.max(y + 1);
        }
        if from <= b {
            out.push((from, b));
        }
    }
}

fn overlap(a: CellRange, b: CellRange) -> Option<CellRange> {
    let r = CellRange { r0: a.r0.max(b.r0), c0: a.c0.max(b.c0), r1: a.r1.min(b.r1), c1: a.c1.min(b.c1) };
    (r.r0 <= r.r1 && r.c0 <= r.c1).then_some(r)
}

impl Workbook {
    /// 이동 옵션. As in Excel it looks inside `selection`, or on the whole
    /// sheet when one cell is selected; `at` is the active cell.
    pub fn go_to_special(&self, sheet: u32, selection: &[CellRange], at: (i32, i32), kind: GoToKind) -> Result<GoToResult> {
        let ws = self.model().workbook.worksheet(sheet)?;
        let (last_row, last_col) = self.dimensions(sheet)?;
        let used = CellRange { r0: 1, c0: 1, r1: last_row.max(1), c1: last_col.max(1) };
        let merged: Vec<CellRange> = ws
            .merged_cells
            .iter()
            .map(|m| CellRange { r0: m.row, c0: m.column, r1: m.row + m.height - 1, c1: m.column + m.width - 1 })
            .collect();
        let selection: Vec<CellRange> = selection.iter().map(|r| r.normalized()).collect();
        // One cell, or one merged cell, means the whole sheet.
        let whole = match selection.as_slice() {
            [] => true,
            [r] => (r.r0, r.c0) == (r.r1, r.c1) || merged.contains(r),
            _ => false,
        };
        let sheet_range = CellRange { r0: 1, c0: 1, r1: LAST_ROW, c1: LAST_COL };
        let scope: Vec<CellRange> = if whole { vec![sheet_range] } else { selection };
        let within = |parts: Vec<CellRange>| -> GoToResult {
            let inside: Vec<CellRange> = parts.iter().flat_map(|p| scope.iter().filter_map(|s| overlap(p.normalized(), *s))).collect();
            from_set(&RangeSet::new(&inside))
        };
        let one = |r: CellRange| GoToResult { ranges: vec![r], cells: RangeSet::new(&[r]).area(), too_many: false };

        Ok(match kind {
            GoToKind::Constants { values } => self.cells_of_type(sheet, &scope, false, values)?,
            GoToKind::Formulas { values } => self.cells_of_type(sheet, &scope, true, values)?,
            GoToKind::Blanks => self.blank_cells(sheet, &scope, used, &merged)?,
            GoToKind::CurrentRegion => one(self.current_region(sheet, at.0, at.1)?),
            GoToKind::LastCell => one(CellRange { r0: used.r1, c0: used.c1, r1: used.r1, c1: used.c1 }),
            GoToKind::VisibleCells => {
                let mut hidden: Vec<CellRange> =
                    ws.rows.iter().filter(|r| r.hidden).map(|r| CellRange { r0: r.r, c0: 1, r1: r.r, c1: LAST_COL }).collect();
                hidden.sort_unstable_by_key(|r| r.r0);
                let hidden_rows = RangeSet::new(&hidden);
                let mut hidden_cols: Vec<(i32, i32)> = ws.cols.iter().filter(|c| c.hidden).map(|c| (c.min, c.max)).collect();
                hidden_cols.sort_unstable();
                let area = if whole { vec![used] } else { scope.clone() };
                visible(&RangeSet::new(&area), &hidden_rows, &hidden_cols)
            }
            GoToKind::Comments => {
                let threads = self.comment_threads(Some(sheet)).into_iter().map(|t| CellRange { r0: t.row, c0: t.col, r1: t.row, c1: t.col });
                let cells = ws.comments.iter().flat_map(|c| sqref_parts(&c.cell_ref)).chain(threads).collect();
                within(cells)
            }
            GoToKind::ConditionalFormats { same } => {
                let rules = ws.conditional_formatting.iter().map(|c| sqref_parts(&c.range));
                within(rules.filter(|p| !same || p.iter().any(|r| r.contains(at.0, at.1))).flatten().collect())
            }
            GoToKind::Validation { same } => {
                let rules = self.validations.iter().filter(|v| v.sheet == sheet).map(|v| sqref_parts(&v.range));
                within(rules.filter(|p| !same || p.iter().any(|r| r.contains(at.0, at.1))).flatten().collect())
            }
            GoToKind::Precedents | GoToKind::Dependents => {
                let areas = if kind == GoToKind::Precedents {
                    self.trace_precedents(sheet, at.0, at.1)
                } else {
                    self.trace_dependents(sheet, at.0, at.1)
                };
                let here: Vec<CellRange> = areas
                    .into_iter()
                    .filter(|a| a.sheet == sheet)
                    .map(|a| CellRange { r0: a.row1, c0: a.col1, r1: a.row2, c1: a.col2 })
                    .collect();
                from_set(&RangeSet::new(&here))
            }
        })
    }

    fn cells_of_type(&self, sheet: u32, scope: &[CellRange], formulas: bool, values: ValueKinds) -> Result<GoToResult> {
        let ws = self.model().workbook.worksheet(sheet)?;
        let scope = RangeSet::new(scope);
        // Data engine formulas and data table results are kept beside the model,
        // which only has their values.
        let is_formula = |stored: bool, r: i32, c: i32| {
            stored
                || self.bridges.contains_key(&(sheet, r, c))
                || self.data_tables.iter().any(|t| t.sheet == sheet && t.results().contains(r, c))
        };
        Ok(from_cells(ws.sheet_data.cells().filter_map(|(r, c, cell)| {
            let (stored, value) = classify(&cell)?;
            (values.has(value) && scope.contains(r, c) && is_formula(stored, r, c) == formulas).then_some((r, c))
        })))
    }

    /// Cells without contents, up to the last used cell. Cells hidden under a
    /// merged cell are left out: what is typed there would never be seen.
    fn blank_cells(&self, sheet: u32, scope: &[CellRange], used: CellRange, merged: &[CellRange]) -> Result<GoToResult> {
        let ws = self.model().workbook.worksheet(sheet)?;
        let inside: Vec<CellRange> = scope.iter().filter_map(|s| overlap(*s, used)).collect();
        let scope = RangeSet::new(&inside);
        let covered: Vec<CellRange> = merged
            .iter()
            .flat_map(|m| crate::datatools::subtract_range(*m, CellRange { r0: m.r0, c0: m.c0, r1: m.r0, c1: m.c0 }))
            .collect();
        let covered = RangeSet::new(&covered);
        // Rows with contents, each with its filled spans.
        let mut filled = ws.sheet_data.cells().filter(|(_, _, cell)| classify(cell).is_some()).map(|(r, c, _)| (r, c)).peekable();
        let mut rects = Rectangles::new();
        let (mut taken, mut left, mut free) = (Vec::new(), Vec::new(), Vec::new());
        for (a, b, spans) in scope.bands() {
            while filled.next_if(|(r, _)| r < a).is_some() {}
            let mut row = *a;
            while row <= *b {
                taken.clear();
                while let Some((_, c)) = filled.next_if(|(r, _)| *r == row) {
                    match taken.last_mut() {
                        Some((_, y)) if c == *y + 1 => *y = c,
                        _ => taken.push((c, c)),
                    }
                }
                // Rows without contents go in one piece, up to where the merged cells change.
                let (under, same_until) = covered.spans_at(row);
                let next_filled = filled.peek().map_or(i32::MAX, |(r, _)| *r);
                let end = if taken.is_empty() { (*b).min(same_until).min(next_filled - 1) } else { row };
                subtract_spans(spans, &taken, &mut left);
                subtract_spans(&left, under, &mut free);
                if !free.is_empty() && !rects.rows(row, end, &free) {
                    return Ok(rects.finish());
                }
                row = end + 1;
            }
        }
        Ok(rects.finish())
    }
}

fn visible(area: &RangeSet, hidden_rows: &RangeSet, hidden_cols: &[(i32, i32)]) -> GoToResult {
    let mut rects = Rectangles::new();
    let mut left = Vec::new();
    for (a, b, spans) in area.bands() {
        subtract_spans(spans, hidden_cols, &mut left);
        let mut row = *a;
        while row <= *b && !left.is_empty() {
            let (hidden, until) = hidden_rows.spans_at(row);
            let end = until.min(*b);
            if hidden.is_empty() && !rects.rows(row, end, &left) {
                return rects.finish();
            }
            row = end + 1;
        }
    }
    rects.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: ValueKinds = ValueKinds { numbers: true, text: true, logicals: true, errors: true };
    const NONE: ValueKinds = ValueKinds { numbers: false, text: false, logicals: false, errors: false };

    fn r(r0: i32, c0: i32, r1: i32, c1: i32) -> CellRange {
        CellRange { r0, c0, r1, c1 }
    }

    fn go(wb: &Workbook, selection: &[CellRange], kind: GoToKind) -> Vec<CellRange> {
        let last = selection.last().unwrap();
        wb.go_to_special(0, selection, (last.r0, last.c0), kind).unwrap().ranges
    }

    /// A: 1, 2, 3 · B: "x", TRUE, #N/A · C: =A1*2, ="t", =1/0 · E5: 9
    fn book() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        let cells = [
            (1, 1, "1"), (2, 1, "2"), (3, 1, "3"),
            (1, 2, "x"), (2, 2, "TRUE"), (3, 2, "#N/A"),
            (1, 3, "=A1*2"), (2, 3, "=\"t\""), (3, 3, "=1/0"),
            (5, 5, "9"),
        ];
        wb.set_inputs(0, &cells.map(|(r, c, s)| (r, c, s.to_string()))).unwrap();
        wb
    }

    #[test]
    fn constants_and_formulas_by_type() {
        let wb = book();
        let a1 = [r(1, 1, 1, 1)];
        let res = wb.go_to_special(0, &a1, (1, 1), GoToKind::Constants { values: ALL }).unwrap();
        assert_eq!((res.ranges, res.cells), (vec![r(1, 1, 3, 2), r(5, 5, 5, 5)], 7));
        let constants = |v| go(&wb, &a1, GoToKind::Constants { values: v });
        assert_eq!(constants(ValueKinds { numbers: true, ..NONE }), vec![r(1, 1, 3, 1), r(5, 5, 5, 5)]);
        assert_eq!(constants(ValueKinds { text: true, ..NONE }), vec![r(1, 2, 1, 2)]);
        assert_eq!(constants(ValueKinds { logicals: true, errors: true, ..NONE }), vec![r(2, 2, 3, 2)]);
        assert!(constants(NONE).is_empty());
        let formulas = |v| go(&wb, &a1, GoToKind::Formulas { values: v });
        assert_eq!(formulas(ALL), vec![r(1, 3, 3, 3)]);
        assert_eq!(formulas(ValueKinds { errors: true, ..NONE }), vec![r(3, 3, 3, 3)]);
        // Only inside a selection of more than one cell.
        assert_eq!(go(&wb, &[r(2, 1, 9, 1), r(1, 2, 1, 3)], GoToKind::Constants { values: ALL }), vec![r(1, 2, 1, 2), r(2, 1, 3, 1)]);
    }

    #[test]
    fn array_results_are_formulas() {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 1, 1, "=SEQUENCE(3)").unwrap();
        let a = [r(1, 1, 1, 1)];
        assert_eq!(go(&wb, &a, GoToKind::Formulas { values: ALL }), vec![r(1, 1, 3, 1)]);
        assert!(go(&wb, &a, GoToKind::Constants { values: ALL }).is_empty());
    }

    #[test]
    fn blanks_stop_at_the_last_cell() {
        let mut wb = book();
        let a1 = [r(1, 1, 1, 1)];
        assert_eq!(go(&wb, &a1, GoToKind::Blanks), vec![r(1, 4, 3, 5), r(4, 1, 4, 5), r(5, 1, 5, 4)]);
        assert_eq!(go(&wb, &[r(1, 1, LAST_ROW, 1)], GoToKind::Blanks), vec![r(4, 1, 5, 1)]);
        // A format is not contents; cells under a merged cell are not blanks to fill.
        wb.set_style(0, r(4, 1, 4, 1), "font.b", "true").unwrap();
        wb.merge(0, r(1, 4, 3, 5), false).unwrap();
        assert_eq!(go(&wb, &a1, GoToKind::Blanks), vec![r(1, 4, 1, 4), r(4, 1, 4, 5), r(5, 1, 5, 4)]);
        wb.set_input(0, 1, 4, "m").unwrap();
        assert_eq!(go(&wb, &a1, GoToKind::Blanks), vec![r(4, 1, 4, 5), r(5, 1, 5, 4)]);
    }

    #[test]
    fn blanks_across_empty_rows_are_one_range() {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 1, 1, "a").unwrap();
        wb.set_input(0, 900_000, 2, "b").unwrap();
        let res = wb.go_to_special(0, &[r(1, 1, 1, 1)], (1, 1), GoToKind::Blanks).unwrap();
        assert_eq!(res.ranges, vec![r(1, 2, 1, 2), r(2, 1, 899_999, 2), r(900_000, 1, 900_000, 1)]);
        assert_eq!(res.cells, 1_800_000 - 2);
    }

    #[test]
    fn visible_cells_skip_hidden_rows_and_columns() {
        let mut wb = book();
        wb.set_hidden(0, crate::refs::Axis::Row, 2, 3, true).unwrap();
        wb.set_hidden(0, crate::refs::Axis::Column, 2, 2, true).unwrap();
        assert_eq!(
            go(&wb, &[r(1, 1, 5, 3)], GoToKind::VisibleCells),
            vec![r(1, 1, 1, 1), r(1, 3, 1, 3), r(4, 1, 5, 1), r(4, 3, 5, 3)]
        );
        assert_eq!(go(&wb, &[r(1, 1, 1, LAST_COL), r(2, 1, 2, LAST_COL)], GoToKind::VisibleCells), vec![r(1, 1, 1, 1), r(1, 3, 1, LAST_COL)]);
    }

    #[test]
    fn regions_memos_and_rules() {
        let mut wb = book();
        let a1 = [r(1, 1, 1, 1)];
        assert_eq!(go(&wb, &a1, GoToKind::CurrentRegion), vec![r(1, 1, 3, 3)]);
        assert_eq!(go(&wb, &a1, GoToKind::LastCell), vec![r(5, 5, 5, 5)]);
        assert!(go(&wb, &a1, GoToKind::Comments).is_empty());
        wb.set_memo(0, 2, 2, Some("m")).unwrap();
        wb.set_memo(0, 3, 2, Some("n")).unwrap();
        assert_eq!(go(&wb, &a1, GoToKind::Comments), vec![r(2, 2, 3, 2)]);

        for range in [r(1, 1, 2, 1), r(4, 4, 4, 4)] {
            let rule = serde_json::json!({ "type": "Formula", "formula": "=A1>0", "format": {}, "stop_if_true": false });
            wb.add_conditional_format(0, range, serde_json::from_value(rule).unwrap()).unwrap();
        }
        assert_eq!(go(&wb, &a1, GoToKind::ConditionalFormats { same: false }), vec![r(1, 1, 2, 1), r(4, 4, 4, 4)]);
        assert_eq!(go(&wb, &a1, GoToKind::ConditionalFormats { same: true }), vec![r(1, 1, 2, 1)]);
        assert!(go(&wb, &a1, GoToKind::Validation { same: false }).is_empty());
    }

    #[test]
    fn precedents_and_dependents_of_the_active_cell() {
        let mut wb = book();
        wb.set_input(0, 7, 1, "=SUM(A1:A3)+E5").unwrap();
        assert_eq!(go(&wb, &[r(7, 1, 7, 1)], GoToKind::Precedents), vec![r(1, 1, 3, 1), r(5, 5, 5, 5)]);
        assert_eq!(go(&wb, &[r(1, 1, 1, 1)], GoToKind::Dependents), vec![r(1, 3, 1, 3), r(7, 1, 7, 1)]);
    }

    #[test]
    fn a_checkerboard_is_too_many_ranges() {
        let mut wb = Workbook::new().unwrap();
        let cells: Vec<_> = (0..20_000).map(|i| (i / 100 + 1, (i % 100) * 2 + 1 + (i / 100) % 2, "1".to_string())).collect();
        wb.set_inputs(0, &cells).unwrap();
        let res = wb.go_to_special(0, &[r(1, 1, 1, 1)], (1, 1), GoToKind::Constants { values: ALL }).unwrap();
        assert_eq!(res, GoToResult { too_many: true, ..Default::default() });
        // Narrower, it fits.
        let res = wb.go_to_special(0, &[r(1, 1, 20, 200)], (1, 1), GoToKind::Constants { values: ALL }).unwrap();
        assert_eq!((res.ranges.len(), res.cells, res.too_many), (2000, 2000, false));
    }
}
