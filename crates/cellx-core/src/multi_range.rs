//! Edits of several separate ranges at once (Ctrl+click selections, 이동 옵션).
//!
//! Every edit here is one undo step: see [`Workbook::as_one_step`].

use ironcalc_base::types::Style;
use serde::Deserialize;

use crate::datatools::Validation;
use crate::objects::{range_a1, value_input, CfRuleInput, PasteOp, PasteSpecial, PasteWhat};
use crate::refs::{self, Axis};
use crate::sheetopts::Guard;
use crate::value::Scalar;
use crate::workbook::{CellRange, RecalcStats, SelectionStats, Workbook};
use crate::{CellxError, Result};

/// Inserting or deleting rows moves the whole sheet each time.
const MAX_LINE_SPANS: usize = 1000;
/// Parts of the `sqref` of one rule.
const MAX_RULE_RANGES: usize = 1000;

fn refuse_over(count: usize, max: usize) -> Result<()> {
    if count > max {
        return Err(CellxError::Calc(format!("선택한 범위가 너무 많습니다: {count} (최대 {max})")));
    }
    Ok(())
}

pub(crate) const MULTI_REFUSED: &str = "다중 선택 영역에는 이 작업을 할 수 없습니다";

/// The cells of several ranges, each cell once however the ranges overlap:
/// bands of rows (disjoint, top to bottom) with their column intervals.
#[derive(Debug, Default)]
pub(crate) struct RangeSet {
    bands: Vec<(i32, i32, Vec<(i32, i32)>)>,
}

impl RangeSet {
    pub(crate) fn new(ranges: &[CellRange]) -> Self {
        let mut rs: Vec<CellRange> = ranges.iter().map(|r| r.normalized()).collect();
        rs.sort_by_key(|r| (r.r0, r.c0));
        let mut cuts: Vec<i32> = rs.iter().flat_map(|r| [r.r0, r.r1 + 1]).collect();
        cuts.sort_unstable();
        cuts.dedup();
        let mut bands = Vec::new();
        let mut active: Vec<CellRange> = Vec::new();
        let mut next = 0;
        for w in cuts.windows(2) {
            let (a, b) = (w[0], w[1] - 1);
            active.retain(|r| r.r1 >= a);
            while next < rs.len() && rs[next].r0 <= a {
                active.push(rs[next]);
                next += 1;
            }
            if !active.is_empty() {
                bands.push((a, b, merge_spans(active.iter().map(|r| (r.c0, r.c1)).collect(), true)));
            }
        }
        RangeSet { bands }
    }

    pub(crate) fn contains(&self, row: i32, col: i32) -> bool {
        let i = self.bands.partition_point(|b| b.1 < row);
        let Some((a, _, spans)) = self.bands.get(i) else { return false };
        if row < *a {
            return false;
        }
        let k = spans.partition_point(|s| s.1 < col);
        spans.get(k).is_some_and(|s| s.0 <= col)
    }

    pub(crate) fn bands(&self) -> &[(i32, i32, Vec<(i32, i32)>)] {
        &self.bands
    }

    /// The column intervals on a row, and the last row that has the same ones.
    pub(crate) fn spans_at(&self, row: i32) -> (&[(i32, i32)], i32) {
        match self.bands.get(self.bands.partition_point(|b| b.1 < row)) {
            Some((a, b, spans)) if *a <= row => (spans, *b),
            Some((a, _, _)) => (&[], a - 1),
            None => (&[], i32::MAX),
        }
    }

    /// Number of cells.
    pub(crate) fn area(&self) -> i64 {
        self.bands.iter().map(|(a, b, s)| (b - a + 1) as i64 * s.iter().map(|(x, y)| (y - x + 1) as i64).sum::<i64>()).sum()
    }

    pub(crate) fn cells(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.bands
            .iter()
            .flat_map(|(a, b, spans)| (*a..=*b).flat_map(move |r| spans.iter().flat_map(move |(x, y)| (*x..=*y).map(move |c| (r, c)))))
    }
}

/// Sorted spans with overlapping ones (and, if `touching`, adjacent ones) joined.
fn merge_spans(mut spans: Vec<(i32, i32)>, touching: bool) -> Vec<(i32, i32)> {
    spans.sort_unstable();
    let gap = i32::from(touching);
    let mut out: Vec<(i32, i32)> = Vec::with_capacity(spans.len());
    for (a, b) in spans {
        match out.last_mut() {
            Some(last) if a < last.1 + 1 + gap => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

fn axis_spans(ranges: &[CellRange], axis: Axis, touching: bool) -> Vec<(i32, i32)> {
    let spans = ranges.iter().map(|r| r.normalized()).map(|r| if axis == Axis::Row { (r.r0, r.r1) } else { (r.c0, r.c1) });
    merge_spans(spans.collect(), touching)
}

/// What 셀 서식 changes: only the given parts.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct FormatChange {
    /// Style paths and values, as in [`Workbook::set_style`].
    #[serde(default)]
    pub styles: Vec<(String, String)>,
    #[serde(default)]
    pub border: Option<BorderChange>,
    #[serde(default)]
    pub locked: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BorderChange {
    pub kind: String,
    pub style: String,
    pub color: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClearWhat {
    Contents,
    Formats,
    All,
}

/// Whole rows or columns of a selection.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineEdit {
    Insert,
    Delete,
    Hide,
    Unhide,
    /// 행 높이 자동 맞춤 (columns are fitted by the screen, which has the fonts).
    Fit,
    /// Row height or column width in pixels.
    Size(f64),
}

/// Several ranges copied together: values and styles as they were, packed into
/// one block the way Excel pastes them.
#[derive(Debug)]
pub(crate) struct MultiClipboard {
    text: String,
    cells: Vec<Vec<(Scalar, Style)>>,
}

impl Workbook {
    pub fn clear_ranges(&mut self, sheet: u32, ranges: &[CellRange], what: ClearWhat) -> Result<RecalcStats> {
        if what == ClearWhat::Contents {
            // Together, so one checked box keeps every box of the selection.
            return self.clear_contents_ranges(sheet, ranges);
        }
        self.as_one_step(|wb| {
            for r in ranges {
                match what {
                    ClearWhat::Contents => unreachable!("handled above"),
                    ClearWhat::Formats => wb.clear_formatting(sheet, *r)?,
                    ClearWhat::All => wb.clear_all(sheet, *r)?,
                };
            }
            Ok(())
        })
    }

    pub fn format_ranges(&mut self, sheet: u32, ranges: &[CellRange], change: &FormatChange) -> Result<RecalcStats> {
        self.as_one_step(|wb| {
            for r in ranges {
                if let Some(locked) = change.locked {
                    wb.set_locked(sheet, *r, locked)?;
                }
                for (path, value) in &change.styles {
                    wb.set_style(sheet, *r, path, value)?;
                }
                if let Some(b) = &change.border {
                    wb.set_border(sheet, *r, &b.kind, &b.style, &b.color)?;
                }
            }
            Ok(())
        })
    }

    /// Ctrl+Enter over every range. The entry was typed in the cell `at`, so
    /// relative references move from there.
    pub fn fill_ranges(&mut self, sheet: u32, ranges: &[CellRange], at: (i32, i32), input: &str) -> Result<RecalcStats> {
        let set = RangeSet::new(ranges);
        self.as_one_step(|wb| {
            for (row, col) in set.cells() {
                if input.starts_with('=') {
                    wb.write_input(sheet, row, col, &refs::offset_refs(input, row - at.0, col - at.1), true)?;
                } else {
                    wb.write_input(sheet, row, col, input, true)?;
                }
            }
            Ok(())
        })
    }

    /// Status bar numbers over every range; a cell in two ranges counts once.
    pub fn selection_stats_of(&self, sheet: u32, ranges: &[CellRange]) -> Result<SelectionStats> {
        if let [one] = ranges {
            return self.selection_stats(sheet, *one);
        }
        let set = RangeSet::new(ranges);
        if set.area() > 200_000 {
            let ws = self.model().workbook.worksheet(sheet)?;
            let cells = ws.sheet_data.cells().map(|(r, c, _)| (r, c)).filter(|(r, c)| set.contains(*r, *c));
            self.stats_of_cells(sheet, cells)
        } else {
            self.stats_of_cells(sheet, set.cells())
        }
    }

    /// Inserts, deletes, hides or resizes the rows (or columns) of every range.
    pub fn edit_lines(&mut self, sheet: u32, axis: Axis, ranges: &[CellRange], edit: LineEdit) -> Result<RecalcStats> {
        // Rows picked one by one each get their own new row, as in Excel.
        let spans = axis_spans(ranges, axis, edit != LineEdit::Insert);
        if matches!(edit, LineEdit::Insert | LineEdit::Delete) {
            refuse_over(spans.len(), MAX_LINE_SPANS)?;
        }
        self.as_one_step(|wb| {
            // From the end, so that earlier positions stay valid.
            for (a, b) in spans.iter().rev().copied() {
                let n = b - a + 1;
                match (edit, axis) {
                    (LineEdit::Insert, Axis::Row) => wb.insert_rows(sheet, a, n).map(drop)?,
                    (LineEdit::Insert, Axis::Column) => wb.insert_columns(sheet, a, n).map(drop)?,
                    (LineEdit::Delete, Axis::Row) => wb.delete_rows(sheet, a, n).map(drop)?,
                    (LineEdit::Delete, Axis::Column) => wb.delete_columns(sheet, a, n).map(drop)?,
                    (LineEdit::Hide, _) => wb.set_hidden(sheet, axis, a, b, true)?,
                    // Unhiding works on the selection and its neighbours, as in Excel.
                    (LineEdit::Unhide, _) => {
                        let last = if axis == Axis::Row { refs::LAST_ROW } else { refs::LAST_COL };
                        wb.set_hidden(sheet, axis, (a - 1).max(1), (b + 1).min(last), false)?
                    }
                    (LineEdit::Fit, Axis::Row) => wb.autofit_rows(sheet, a, b)?,
                    (LineEdit::Fit, Axis::Column) => {}
                    (LineEdit::Size(px), Axis::Row) => wb.set_row_height(sheet, a, b, px)?,
                    (LineEdit::Size(px), Axis::Column) => wb.set_column_width(sheet, a, b, px)?,
                }
            }
            Ok(())
        })
    }

    /// One conditional formatting rule over every range (xlsx `sqref` with several parts).
    pub fn add_conditional_format_to(&mut self, sheet: u32, ranges: &[CellRange], rule: CfRuleInput) -> Result<RecalcStats> {
        refuse_over(ranges.len(), MAX_RULE_RANGES)?;
        for r in ranges {
            self.guard(sheet, *r, Guard::FormatCells)?;
        }
        let sqref = sqref_of(ranges);
        self.as_one_step(|wb| Ok(wb.um.add_conditional_formatting(sheet, &sqref, rule)?))
    }

    /// One validation rule over every range, or none (`None` clears them).
    pub fn set_validation_of(&mut self, sheet: u32, ranges: &[CellRange], rule: Option<Validation>) -> Result<RecalcStats> {
        if rule.is_some() {
            refuse_over(ranges.len(), MAX_RULE_RANGES)?;
        }
        for r in ranges {
            self.guard(sheet, *r, Guard::FormatCells)?;
        }
        self.as_one_step(|wb| {
            for r in ranges {
                wb.clear_validation(sheet, *r)?;
            }
            if let Some(mut v) = rule {
                v.sheet = sheet;
                v.range = sqref_of(ranges);
                wb.push_validation(v);
            }
            Ok(())
        })
    }

    /// Ctrl+C on several ranges. Excel allows it when they cover the same rows
    /// or the same columns and pastes them as one block, with formulas turned
    /// into their values.
    pub fn copy_ranges(&mut self, sheet: u32, ranges: &[CellRange], cut: bool) -> Result<String> {
        if let [one] = ranges {
            return self.copy(sheet, *one, cut);
        }
        let mut rs: Vec<CellRange> = ranges.iter().map(|r| r.normalized()).collect();
        rs.sort_by_key(|r| (r.r0, r.c0));
        rs.dedup();
        let side_by_side = rs.windows(2).all(|w| w[0].r0 == w[1].r0 && w[0].r1 == w[1].r1 && w[0].c1 < w[1].c0);
        let stacked = rs.windows(2).all(|w| w[0].c0 == w[1].c0 && w[0].c1 == w[1].c1 && w[0].r1 < w[1].r0);
        if cut || rs.is_empty() || !(side_by_side || stacked) {
            return Err(CellxError::Calc(MULTI_REFUSED.into()));
        }
        // Whole rows and columns stop at the last used cell.
        let (last_row, last_col) = self.dimensions(sheet)?;
        for r in &mut rs {
            if r.r1 >= refs::LAST_ROW {
                r.r1 = last_row.max(r.r0);
            }
            if r.c1 >= refs::LAST_COL {
                r.c1 = last_col.max(r.c0);
            }
        }
        let mut cells: Vec<Vec<(Scalar, Style)>> = Vec::new();
        let mut lines: Vec<Vec<String>> = Vec::new();
        for (i, r) in rs.iter().enumerate() {
            for row in r.r0..=r.r1 {
                let at = if stacked { cells.len() } else { (row - r.r0) as usize };
                if stacked || i == 0 {
                    cells.push(Vec::new());
                    lines.push(Vec::new());
                }
                for col in r.c0..=r.c1 {
                    cells[at].push((self.value(sheet, row, col)?, self.um.get_cell_style(sheet, row, col)?));
                    lines[at].push(tsv_field(&self.model().get_formatted_cell_value(sheet, row, col)?));
                }
            }
        }
        let text = lines.iter().map(|l| l.join("\t")).collect::<Vec<_>>().join("\n");
        self.clipboard = None;
        self.multi_clipboard = Some(MultiClipboard { text: text.clone(), cells });
        Ok(text)
    }

    /// Whether `text` is what [`Self::copy_ranges`] put on the clipboard.
    pub(crate) fn is_multi_copy(&self, text: &str) -> bool {
        let norm = |s: &str| s.replace("\r\n", "\n").trim_end_matches('\n').to_string();
        self.multi_clipboard.as_ref().is_some_and(|m| norm(&m.text) == norm(text))
    }

    pub(crate) fn paste_multi(&mut self, sheet: u32, at_row: i32, at_col: i32, opts: PasteSpecial) -> Result<RecalcStats> {
        let supported = matches!(opts.what, PasteWhat::All | PasteWhat::Formulas | PasteWhat::Values | PasteWhat::Formats);
        if opts.op != PasteOp::None || !supported {
            return Err(CellxError::Calc(MULTI_REFUSED.into()));
        }
        let Some(clip) = self.multi_clipboard.take() else {
            return Err(CellxError::Calc("먼저 셀을 복사하세요".into()));
        };
        let result = self.as_one_step(|wb| wb.write_multi(&clip, sheet, at_row, at_col, opts));
        self.multi_clipboard = Some(clip);
        result
    }

    fn write_multi(&mut self, clip: &MultiClipboard, sheet: u32, at_row: i32, at_col: i32, opts: PasteSpecial) -> Result<()> {
        let (h, w) = (clip.cells.len(), clip.cells.first().map_or(0, Vec::len));
        let (th, tw) = if opts.transpose { (w, h) } else { (h, w) };
        let from = |r: usize, c: usize| if opts.transpose { &clip.cells[c][r] } else { &clip.cells[r][c] };
        let mut styles: Vec<Vec<Style>> = Vec::with_capacity(th);
        for r in 0..th {
            let mut line = Vec::with_capacity(tw);
            for c in 0..tw {
                let (value, style) = from(r, c);
                let (row, col) = (at_row + r as i32, at_col + c as i32);
                let skip = opts.skip_blanks && matches!(value, Scalar::Empty);
                if opts.what != PasteWhat::Formats && !skip {
                    self.write_input(sheet, row, col, &value_input(value), true)?;
                }
                line.push(if skip { self.um.get_cell_style(sheet, row, col)? } else { style.clone() });
            }
            styles.push(line);
        }
        if matches!(opts.what, PasteWhat::All | PasteWhat::Formats) {
            let target = CellRange { r0: at_row, c0: at_col, r1: at_row + th as i32 - 1, c1: at_col + tw as i32 - 1 };
            self.guard(sheet, target, Guard::FormatCells)?;
            self.select(sheet, target)?;
            self.um.on_paste_styles(&styles)?;
        }
        Ok(())
    }
}

/// `A1:B2 D4`, top-left range first (relative rules are anchored there).
fn sqref_of(ranges: &[CellRange]) -> String {
    let mut rs: Vec<CellRange> = ranges.iter().map(|r| r.normalized()).collect();
    rs.sort_by_key(|r| (r.r0, r.c0));
    rs.dedup();
    rs.into_iter().map(range_a1).collect::<Vec<_>>().join(" ")
}

fn tsv_field(s: &str) -> String {
    if s.contains(['\t', '\n', '\r', '"']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(r0: i32, c0: i32, r1: i32, c1: i32) -> CellRange {
        CellRange { r0, c0, r1, c1 }
    }

    /// A1:C5 = 11, 12, 13 / 21, 22, 23 / …
    fn book() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        let cells: Vec<_> = (1..=5).flat_map(|r| (1..=3).map(move |c| (r, c, format!("{}", r * 10 + c)))).collect();
        wb.set_inputs(0, &cells).unwrap();
        wb
    }

    fn input(wb: &Workbook, row: i32, col: i32) -> String {
        wb.input(0, row, col).unwrap()
    }

    #[test]
    fn range_set_counts_each_cell_once() {
        let s = RangeSet::new(&[r(1, 1, 3, 2), r(2, 2, 5, 4), r(9, 9, 9, 9), r(5, 4, 2, 2)]);
        assert_eq!(s.area(), 6 + 12 - 2 + 1);
        assert_eq!(s.cells().count() as i64, s.area());
        assert!(s.contains(2, 2) && s.contains(5, 4) && s.contains(9, 9));
        assert!(!s.contains(1, 3) && !s.contains(4, 1) && !s.contains(6, 2) && !s.contains(10, 9));
        for (row, col) in s.cells() {
            assert!(s.contains(row, col));
        }
        assert_eq!(RangeSet::new(&[]).area(), 0);
    }

    #[test]
    fn clearing_is_one_undo_step() {
        let mut wb = book();
        wb.clear_ranges(0, &[r(1, 1, 2, 1), r(4, 3, 5, 3)], ClearWhat::Contents).unwrap();
        assert_eq!((input(&wb, 1, 1), input(&wb, 5, 3), input(&wb, 3, 1)), (String::new(), String::new(), "31".into()));
        wb.undo().unwrap();
        assert_eq!((input(&wb, 1, 1), input(&wb, 2, 1), input(&wb, 5, 3)), ("11".into(), "21".into(), "53".into()));
        wb.redo().unwrap();
        assert_eq!((input(&wb, 1, 1), input(&wb, 5, 3)), (String::new(), String::new()));
    }

    #[test]
    fn formatting_is_one_undo_step() {
        let mut wb = book();
        let change = FormatChange {
            styles: vec![("font.b".into(), "true".into()), ("num_fmt".into(), "0.00".into())],
            border: Some(BorderChange { kind: "Outer".into(), style: "thin".into(), color: "#000000".into() }),
            locked: Some(false),
        };
        wb.format_ranges(0, &[r(1, 1, 1, 1), r(3, 3, 3, 3)], &change).unwrap();
        let d = |wb: &Workbook, row, col| wb.detail(0, row, col).unwrap().style;
        assert!(d(&wb, 1, 1).bold && d(&wb, 3, 3).bold && !d(&wb, 2, 2).bold);
        assert_eq!(d(&wb, 3, 3).num_fmt, "0.00");
        assert!(!wb.is_locked(0, 3, 3));
        wb.undo().unwrap();
        assert!(!d(&wb, 1, 1).bold && !d(&wb, 3, 3).bold && wb.is_locked(0, 3, 3));
        assert_eq!(input(&wb, 1, 1), "11", "the step before is still there");
    }

    #[test]
    fn a_refused_range_leaves_everything_as_it_was() {
        let mut wb = book();
        wb.set_input(0, 8, 1, "=SUM(A1:A5)").unwrap();
        wb.set_locked(0, r(1, 1, 2, 1), false).unwrap();
        wb.protect_sheet(0, None, Default::default()).unwrap();
        assert!(wb.clear_ranges(0, &[r(1, 1, 2, 1), r(4, 1, 4, 1)], ClearWhat::Contents).is_err());
        assert_eq!((input(&wb, 1, 1), input(&wb, 4, 1)), ("11".into(), "41".into()));
        assert_eq!(wb.value(0, 8, 1).unwrap(), Scalar::Number(155.0));
        // The failed edit is not an undo step: this undoes the protection.
        wb.undo().unwrap();
        wb.clear_ranges(0, &[r(1, 1, 2, 1), r(4, 1, 4, 1)], ClearWhat::Contents).unwrap();
        assert_eq!(wb.value(0, 8, 1).unwrap(), Scalar::Number(82.0));
    }

    #[test]
    fn filling_moves_references_from_the_active_cell() {
        let mut wb = book();
        wb.fill_ranges(0, &[r(1, 5, 2, 5), r(4, 5, 4, 5)], (4, 5), "=A4*2").unwrap();
        assert_eq!((input(&wb, 1, 5), input(&wb, 2, 5), input(&wb, 4, 5)), ("=A1*2".into(), "=A2*2".into(), "=A4*2".into()));
        assert_eq!(wb.value(0, 2, 5).unwrap(), Scalar::Number(42.0));
        assert_eq!(input(&wb, 3, 5), "");
        wb.undo().unwrap();
        assert_eq!((input(&wb, 1, 5), input(&wb, 4, 5)), (String::new(), String::new()));
    }

    #[test]
    fn stats_cover_every_range() {
        let wb = book();
        let st = wb.selection_stats_of(0, &[r(1, 1, 2, 1), r(2, 1, 3, 1), r(5, 3, 5, 3)]).unwrap();
        assert_eq!((st.count, st.sum), (4, 11.0 + 21.0 + 31.0 + 53.0));
        // Whole columns look only at stored cells.
        let st = wb.selection_stats_of(0, &[r(1, 1, 1_048_576, 1), r(1, 3, 1_048_576, 3)]).unwrap();
        assert_eq!((st.count, st.sum), (10, 155.0 + 165.0));
    }

    #[test]
    fn rows_and_columns_change_together() {
        let mut wb = book();
        wb.set_input(0, 9, 1, "=A5").unwrap();
        wb.edit_lines(0, Axis::Row, &[r(4, 1, 4, 3), r(1, 1, 2, 3)], LineEdit::Delete).unwrap();
        assert_eq!((input(&wb, 1, 1), input(&wb, 2, 1), input(&wb, 6, 1)), ("31".into(), "51".into(), "=A2".into()));
        wb.undo().unwrap();
        assert_eq!((input(&wb, 1, 1), input(&wb, 4, 1), input(&wb, 9, 1)), ("11".into(), "41".into(), "=A5".into()));
        assert_eq!(wb.value(0, 9, 1).unwrap(), Scalar::Number(51.0));
        wb.edit_lines(0, Axis::Column, &[r(1, 1, 5, 1), r(1, 3, 5, 3)], LineEdit::Insert).unwrap();
        assert_eq!((input(&wb, 1, 1), input(&wb, 1, 2), input(&wb, 1, 3), input(&wb, 1, 5)), (String::new(), "11".into(), "12".into(), "13".into()));
        wb.undo().unwrap();
        wb.edit_lines(0, Axis::Column, &[r(1, 1, 5, 1), r(1, 3, 5, 3)], LineEdit::Size(150.0)).unwrap();
        assert!((wb.col_px(0, 1) - 150.0).abs() < 1.0 && (wb.col_px(0, 3) - 150.0).abs() < 1.0 && wb.col_px(0, 2) < 140.0);
        wb.undo().unwrap();
        assert!(wb.col_px(0, 1) < 140.0 && wb.col_px(0, 3) < 140.0);
    }

    #[test]
    fn aligned_ranges_copy_as_one_block_of_values() {
        let mut wb = book();
        wb.set_input(0, 1, 3, "=A1+1").unwrap();
        wb.set_style(0, r(1, 3, 1, 3), "font.b", "true").unwrap();
        let text = wb.copy_ranges(0, &[r(1, 3, 2, 3), r(1, 1, 2, 1)], false).unwrap();
        assert_eq!(text, "11\t12\n21\t23");
        // Pasting over a copied range still pastes what was copied.
        wb.paste(0, 1, 3, &text).unwrap();
        assert_eq!((input(&wb, 1, 3), input(&wb, 1, 4), input(&wb, 2, 4)), ("11".into(), "12".into(), "23".into()));
        assert!(wb.detail(0, 1, 4).unwrap().style.bold && !wb.detail(0, 1, 3).unwrap().style.bold);
        wb.undo().unwrap();
        assert_eq!((input(&wb, 1, 3), input(&wb, 1, 4)), ("=A1+1".into(), String::new()));
        // One above the other.
        assert_eq!(wb.copy_ranges(0, &[r(4, 1, 5, 2), r(1, 1, 1, 2)], false).unwrap(), "11\t12\n41\t42\n51\t52");
        // Ranges that do not line up, and cutting, are refused.
        assert!(wb.copy_ranges(0, &[r(1, 1, 2, 1), r(2, 3, 3, 3)], false).is_err());
        assert!(wb.copy_ranges(0, &[r(1, 1, 2, 1), r(1, 3, 2, 3)], true).is_err());
        // A later ordinary copy replaces it.
        let one = wb.copy(0, r(1, 1, 1, 1), false).unwrap();
        wb.paste(0, 7, 7, &one).unwrap();
        assert_eq!((input(&wb, 7, 7), input(&wb, 7, 8)), ("11".into(), String::new()));
    }

    #[test]
    fn rules_cover_every_range() {
        let mut wb = book();
        let v: Validation = serde_json::from_value(serde_json::json!({
            "sheet": 0, "range": "", "kind": "WholeNumber", "op": "Between", "formula1": "1", "formula2": "9",
            "allow_blank": true, "in_cell_dropdown": true, "show_input": true, "input_title": "", "input_message": "",
            "show_error": true, "error_style": "Stop", "error_title": "", "error_message": ""
        }))
        .unwrap();
        let parts = [r(3, 3, 3, 3), r(1, 1, 2, 1)];
        wb.set_validation_of(0, &parts, Some(v)).unwrap();
        assert_eq!(wb.validation_at(0, 3, 3).unwrap().range, "A1:A2 C3");
        assert!(wb.validation_at(0, 2, 2).is_none());
        wb.set_validation_of(0, &[r(1, 1, 1, 1), r(3, 3, 3, 3)], None).unwrap();
        assert_eq!(wb.validation_at(0, 2, 1).unwrap().range, "A2");
        wb.undo().unwrap();
        wb.undo().unwrap();
        assert!(wb.validation_at(0, 1, 1).is_none());

        let rule: CfRuleInput = serde_json::from_value(serde_json::json!({
            "type": "Formula", "formula": "=A1>0", "format": {}, "stop_if_true": false
        }))
        .unwrap();
        wb.add_conditional_format_to(0, &parts, rule).unwrap();
        let list = wb.conditional_formats(0).unwrap();
        assert_eq!((list.len(), list[0].range.as_str()), (1, "A1:A2 C3"));
        wb.undo().unwrap();
        assert!(wb.conditional_formats(0).unwrap().is_empty());

        // Too many separate rows to move the sheet that often.
        let rows: Vec<CellRange> = (1..=1001).map(|k| r(k * 2, 1, k * 2, 1)).collect();
        assert!(wb.edit_lines(0, Axis::Row, &rows, LineEdit::Delete).is_err());
    }
}
