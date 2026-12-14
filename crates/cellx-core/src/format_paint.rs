//! 서식 복사(Format Painter): number formats, fonts, fills, borders, alignment,
//! conditional formatting and merges of a source range painted onto a target,
//! repeating the source shape over a larger target. Contents are never changed.

use std::collections::BTreeSet;

use ironcalc_base::cf_types::CfRule;
use ironcalc_base::types::Style;

use crate::error::{CellxError, Result};
use crate::refs::{self, column_name, LAST_COL, LAST_ROW};
use crate::sheetopts::Guard;
use crate::workbook::{CellRange, RecalcStats, Workbook};

/// The most cells one stroke styles one by one.
const MAX_CELLS: i64 = 2_000_000;

impl Workbook {
    /// The range a stroke paints: a single target cell takes the source's shape,
    /// whole columns (rows) of the source stay whole, and a column or row
    /// selection of the target is cut off at the used part of the sheet.
    fn painted_range(&self, src_sheet: u32, src: CellRange, sheet: u32, target: CellRange) -> Result<CellRange> {
        let (h, w) = (src.r1 - src.r0 + 1, src.c1 - src.c0 + 1);
        let mut t = target;
        let (full_cols, full_rows) = (h == LAST_ROW, w == LAST_COL);
        if full_cols && !full_rows {
            let n = if t.c1 > t.c0 { t.c1 - t.c0 + 1 } else { w };
            return Ok(CellRange { r0: 1, c0: t.c0, r1: LAST_ROW, c1: (t.c0 + n - 1).min(LAST_COL) });
        }
        if full_rows && !full_cols {
            let n = if t.r1 > t.r0 { t.r1 - t.r0 + 1 } else { h };
            return Ok(CellRange { r0: t.r0, c0: 1, r1: (t.r0 + n - 1).min(LAST_ROW), c1: LAST_COL });
        }
        if t.r0 == t.r1 && t.c0 == t.c1 {
            t.r1 = (t.r0 + h - 1).min(LAST_ROW);
            t.c1 = (t.c0 + w - 1).min(LAST_COL);
        }
        let (rows, cols) = self.dimensions(sheet)?;
        if t.r0 == 1 && t.r1 == LAST_ROW {
            t.r1 = rows.max(self.dimensions(src_sheet)?.0).max(h.min(LAST_ROW));
        }
        if t.c0 == 1 && t.c1 == LAST_COL {
            t.c1 = cols.max(self.dimensions(src_sheet)?.1).max(w.min(LAST_COL));
        }
        Ok(t)
    }

    /// Paints the formats of `src` onto `target` as one undo step and returns the
    /// painted range.
    pub fn paint_format(
        &mut self,
        src_sheet: u32,
        src: CellRange,
        sheet: u32,
        target: CellRange,
    ) -> Result<(CellRange, RecalcStats)> {
        let mut src = src.normalized();
        // A merged cell in the source counts with all of its area.
        for m in self.um.get_merged_cells(src_sheet)? {
            let m = CellRange { r0: m.row, c0: m.column, r1: m.row + m.height - 1, c1: m.column + m.width - 1 };
            if m.intersects(&src) {
                src = CellRange { r0: src.r0.min(m.r0), c0: src.c0.min(m.c0), r1: src.r1.max(m.r1), c1: src.c1.max(m.c1) };
            }
        }
        // The whole sheet as a source: only its used columns carry formats.
        if src.r0 == 1 && src.r1 == LAST_ROW && src.c0 == 1 && src.c1 == LAST_COL {
            src.c1 = self.dimensions(src_sheet)?.1.max(self.dimensions(sheet)?.1).max(1);
        }
        let t = self.painted_range(src_sheet, src, sheet, target.normalized())?;
        let (h, w) = (src.r1 - src.r0 + 1, src.c1 - src.c0 + 1);
        let (th, tw) = (t.r1 - t.r0 + 1, t.c1 - t.c0 + 1);
        let (full_cols, full_rows) = (h == LAST_ROW, w == LAST_COL);
        self.guard(sheet, t, Guard::FormatCells)?;
        if full_cols {
            self.guard(sheet, t, Guard::FormatColumns)?;
        }
        if full_rows {
            self.guard(sheet, t, Guard::FormatRows)?;
        }
        if !full_cols && !full_rows && th as i64 * tw as i64 > MAX_CELLS {
            return Err(CellxError::Calc("서식을 붙일 범위가 너무 큽니다".into()));
        }

        // Everything is read before anything is written: the ranges may overlap.
        let merges: Vec<CellRange> = self
            .um
            .get_merged_cells(src_sheet)?
            .iter()
            .map(|m| CellRange { r0: m.row, c0: m.column, r1: m.row + m.height - 1, c1: m.column + m.width - 1 })
            .filter(|m| src.contains(m.r0, m.c0) && src.contains(m.r1, m.c1))
            .collect();
        let rules = self.painted_rules(src_sheet, src, t)?;

        let mut columns = Vec::new();
        let mut rows: Vec<(i32, Option<Style>)> = Vec::new();
        let mut cells: Vec<(i32, i32, Style)> = Vec::new();
        let mut widths = Vec::new();
        let mut heights = Vec::new();
        let mut block: Vec<Vec<Style>> = Vec::new();
        if full_cols {
            let used = self.used_lines(&[src_sheet, sheet], true)?;
            for k in 0..tw {
                let (sc, tc) = (src.c0 + k % w, t.c0 + k);
                widths.push((tc, self.col_px(src_sheet, sc)));
                columns.push((tc, self.model().get_column_style(src_sheet, sc)?));
                for &r in &used {
                    cells.push((r, tc, self.um.get_cell_style(src_sheet, r, sc)?));
                }
            }
        } else if full_rows {
            let used = self.used_lines(&[src_sheet, sheet], false)?;
            for k in 0..th {
                let (sr, tr) = (src.r0 + k % h, t.r0 + k);
                heights.push((tr, self.row_px(src_sheet, sr)));
                rows.push((tr, self.model().get_row_style(src_sheet, sr)?));
                for &c in &used {
                    cells.push((tr, c, self.um.get_cell_style(src_sheet, sr, c)?));
                }
            }
        } else {
            for r in 0..h.min(th) {
                let mut line = Vec::new();
                for c in 0..w.min(tw) {
                    line.push(self.um.get_cell_style(src_sheet, src.r0 + r, src.c0 + c)?);
                }
                block.push(line);
            }
        }

        let start = self.begin();
        for (c, px) in widths {
            self.um.set_columns_width(sheet, c, c, px)?;
        }
        for (r, px) in heights {
            self.um.set_rows_height(sheet, r, r, px)?;
        }
        self.um.unmerge_cells(&t.area(sheet))?;
        self.paint_merges(sheet, src, t, &merges)?;
        if full_cols || full_rows {
            self.um.paint_styles(sheet, &columns, &rows, &cells)?;
        } else {
            self.select(sheet, t)?;
            self.um.on_paste_styles(&block)?;
        }
        self.paint_rules(sheet, t, rules)?;
        let stats = self.commit(start)?;
        Ok((t, stats))
    }

    /// Rows (or columns) with cells or a line style on any of the sheets.
    fn used_lines(&self, sheets: &[u32], rows: bool) -> Result<Vec<i32>> {
        let mut out = BTreeSet::new();
        for &s in sheets {
            let ws = self.model().workbook.worksheet(s)?;
            for (r, c, _) in ws.sheet_data.cells() {
                out.insert(if rows { r } else { c });
            }
            if rows {
                out.extend(ws.rows.iter().filter(|r| r.custom_format).map(|r| r.r));
            } else {
                for col in ws.cols.iter().filter(|c| c.style.is_some()) {
                    out.extend(col.min..=col.max.min(col.min + 255));
                }
            }
        }
        Ok(out.into_iter().collect())
    }

    /// Repeats the source's merged cells over the target. A block that would
    /// hide a second value stays unmerged, so nothing is lost.
    fn paint_merges(&mut self, sheet: u32, src: CellRange, t: CellRange, merges: &[CellRange]) -> Result<()> {
        if merges.is_empty() {
            return Ok(());
        }
        let (h, w) = (src.r1 - src.r0 + 1, src.c1 - src.c0 + 1);
        let mut wanted = Vec::new();
        let mut top = t.r0;
        while top <= t.r1 {
            let mut left = t.c0;
            while left <= t.c1 {
                for m in merges {
                    let r = CellRange {
                        r0: top + m.r0 - src.r0,
                        c0: left + m.c0 - src.c0,
                        r1: top + m.r1 - src.r0,
                        c1: left + m.c1 - src.c0,
                    };
                    if r.r1 <= t.r1 && r.c1 <= t.c1 {
                        wanted.push(r);
                    }
                }
                if wanted.len() > 10_000 {
                    return Err(CellxError::Calc("병합할 셀이 너무 많습니다".into()));
                }
                left += w;
            }
            top += h;
        }
        let filled: Vec<(i32, i32)> = self
            .model()
            .workbook
            .worksheet(sheet)?
            .sheet_data
            .cells()
            .filter(|(r, c, _)| t.contains(*r, *c) && !self.model().is_empty_cell(sheet, *r, *c).unwrap_or(true))
            .map(|(r, c, _)| (r, c))
            .collect();
        for m in wanted {
            if filled.iter().filter(|(r, c)| m.contains(*r, *c)).count() > 1 {
                continue;
            }
            self.um.merge_cells(&m.area(sheet))?;
        }
        Ok(())
    }

    /// The conditional formatting rules touching the source, with the areas of
    /// the target each of them has to cover, lowest priority first.
    fn painted_rules(&self, src_sheet: u32, src: CellRange, t: CellRange) -> Result<Vec<PaintedRule>> {
        let (h, w) = (src.r1 - src.r0 + 1, src.c1 - src.c0 + 1);
        let mut out = Vec::new();
        for (index, cf) in self.model().workbook.worksheet(src_sheet)?.conditional_formatting.iter().enumerate() {
            let areas = areas_of(&cf.range);
            let mut painted = Vec::new();
            for a in &areas {
                let Some(i) = intersection(*a, src) else { continue };
                for (r0, r1) in tile(i.r0 - src.r0, i.r1 - src.r0, h, t.r0, t.r1)? {
                    for (c0, c1) in tile(i.c0 - src.c0, i.c1 - src.c0, w, t.c0, t.c1)? {
                        painted.push(CellRange { r0, c0, r1, c1 });
                        if painted.len() > 10_000 {
                            return Err(CellxError::Calc("조건부 서식을 붙일 범위가 너무 많습니다".into()));
                        }
                    }
                }
            }
            if !painted.is_empty() {
                out.push((
                    cf.priority,
                    PaintedRule { src_sheet, index, anchor: anchor_of(&areas), rule: cf.cf_rule.clone(), painted },
                ));
            }
        }
        out.sort_by_key(|(p, _)| *p);
        Ok(out.into_iter().map(|(_, r)| r).collect())
    }

    /// Takes the target out of the rules already there, then extends the painted
    /// rules (same sheet) or copies them over (another sheet).
    fn paint_rules(&mut self, sheet: u32, t: CellRange, painted: Vec<PaintedRule>) -> Result<()> {
        let existing: Vec<(String, CfRule)> = self
            .model()
            .workbook
            .worksheet(sheet)?
            .conditional_formatting
            .iter()
            .map(|cf| (cf.range.clone(), cf.cf_rule.clone()))
            .collect();
        let mut doomed = Vec::new();
        for (index, (range, rule)) in existing.into_iter().enumerate() {
            let old = areas_of(&range);
            let mut new: Vec<CellRange> = old.iter().flat_map(|a| subtract(*a, t)).collect();
            if let Some(p) = painted.iter().find(|p| p.src_sheet == sheet && p.index == index) {
                new.extend(p.painted.iter().copied());
            }
            if new == old {
                continue;
            }
            if new.is_empty() {
                doomed.push(index);
                continue;
            }
            let moved = moved_rule(rule, anchor_of(&old), anchor_of(&new));
            self.um.set_conditional_formatting_stored(sheet, index as u32, &sqref(&new), moved)?;
        }
        for index in doomed.into_iter().rev() {
            self.um.delete_conditional_formatting(sheet, index as u32)?;
        }
        for p in painted.into_iter().filter(|p| p.src_sheet != sheet) {
            let rule = moved_rule(p.rule, p.anchor, anchor_of(&p.painted));
            self.um.add_conditional_formatting_stored(sheet, &sqref(&p.painted), rule)?;
        }
        Ok(())
    }
}

struct PaintedRule {
    src_sheet: u32,
    index: usize,
    anchor: (i32, i32),
    rule: CfRule,
    painted: Vec<CellRange>,
}

fn areas_of(range: &str) -> Vec<CellRange> {
    range
        .split_whitespace()
        .filter_map(|part| {
            let (_, r0, c0, r1, c1) = crate::extras::parse_range(part)?;
            Some(CellRange { r0, c0, r1, c1 }.normalized())
        })
        .collect()
}

fn sqref(areas: &[CellRange]) -> String {
    let parts: Vec<String> = areas
        .iter()
        .map(|a| {
            let first = format!("{}{}", column_name(a.c0), a.r0);
            if a.r0 == a.r1 && a.c0 == a.c1 {
                first
            } else {
                format!("{first}:{}{}", column_name(a.c1), a.r1)
            }
        })
        .collect();
    parts.join(" ")
}

/// The top-left of the bounding box, which relative references of a rule count from.
fn anchor_of(areas: &[CellRange]) -> (i32, i32) {
    let row = areas.iter().map(|a| a.r0).min().unwrap_or(1);
    let col = areas.iter().map(|a| a.c0).min().unwrap_or(1);
    (row, col)
}

fn moved_rule(mut rule: CfRule, from: (i32, i32), to: (i32, i32)) -> CfRule {
    let (dr, dc) = (to.0 - from.0, to.1 - from.1);
    if (dr, dc) == (0, 0) {
        return rule;
    }
    let move_formula = |f: &mut String| {
        let bare = !f.starts_with('=');
        let moved = refs::offset_refs(&format!("={}", f.trim_start_matches('=')), dr, dc);
        *f = if bare { moved.trim_start_matches('=').to_string() } else { moved };
    };
    match &mut rule {
        CfRule::CellIs { formula, formula2, .. } => {
            move_formula(formula);
            if let Some(f) = formula2 {
                move_formula(f);
            }
        }
        CfRule::Formula { formula, .. } => move_formula(formula),
        _ => {}
    }
    rule
}

fn intersection(a: CellRange, b: CellRange) -> Option<CellRange> {
    let r = CellRange { r0: a.r0.max(b.r0), c0: a.c0.max(b.c0), r1: a.r1.min(b.r1), c1: a.c1.min(b.c1) };
    (r.r0 <= r.r1 && r.c0 <= r.c1).then_some(r)
}

/// `a` without `hole`, as up to four rectangles.
fn subtract(a: CellRange, hole: CellRange) -> Vec<CellRange> {
    let Some(i) = intersection(a, hole) else { return vec![a] };
    let mut out = Vec::new();
    if a.r0 < i.r0 {
        out.push(CellRange { r1: i.r0 - 1, ..a });
    }
    if i.r1 < a.r1 {
        out.push(CellRange { r0: i.r1 + 1, ..a });
    }
    if a.c0 < i.c0 {
        out.push(CellRange { r0: i.r0, r1: i.r1, c0: a.c0, c1: i.c0 - 1 });
    }
    if i.c1 < a.c1 {
        out.push(CellRange { r0: i.r0, r1: i.r1, c0: i.c1 + 1, c1: a.c1 });
    }
    out
}

/// One axis of repeating a source of length `len` over `t0..=t1`: where the
/// offsets `a..=b` land. A part covering the whole length becomes one run.
fn tile(a: i32, b: i32, len: i32, t0: i32, t1: i32) -> Result<Vec<(i32, i32)>> {
    if a == 0 && b == len - 1 {
        return Ok(vec![(t0, t1)]);
    }
    let mut out = Vec::new();
    let mut start = t0;
    while start <= t1 {
        if start + a <= t1 {
            out.push((start + a, (start + b).min(t1)));
        }
        if out.len() > 10_000 {
            return Err(CellxError::Calc("조건부 서식을 붙일 범위가 너무 많습니다".into()));
        }
        start += len;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Scalar;

    fn r(r0: i32, c0: i32, r1: i32, c1: i32) -> CellRange {
        CellRange { r0, c0, r1, c1 }
    }

    fn bold(wb: &Workbook, sheet: u32, row: i32, col: i32) -> bool {
        wb.um.get_cell_style(sheet, row, col).unwrap().font.b
    }

    #[test]
    fn a_single_cell_takes_the_source_shape_and_larger_targets_repeat_it() {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 5, 5, "keep").unwrap();
        wb.set_style(0, r(1, 1, 1, 1), "font.b", "true").unwrap();
        wb.set_style(0, r(1, 2, 1, 2), "num_fmt", "0.00").unwrap();
        let (painted, _) = wb.paint_format(0, r(1, 1, 1, 2), 0, r(3, 3, 3, 3)).unwrap();
        assert_eq!(painted, r(3, 3, 3, 4));
        assert!(bold(&wb, 0, 3, 3) && !bold(&wb, 0, 3, 4));
        assert_eq!(wb.um.get_cell_style(0, 3, 4).unwrap().num_fmt, "0.00");

        wb.paint_format(0, r(1, 1, 1, 2), 0, r(5, 1, 6, 5)).unwrap();
        assert!(bold(&wb, 0, 5, 1) && bold(&wb, 0, 6, 3) && bold(&wb, 0, 6, 5));
        assert!(!bold(&wb, 0, 6, 4) && !bold(&wb, 0, 6, 6));
        // Contents stay, and one undo takes the whole stroke back.
        assert_eq!(wb.input(0, 5, 5).unwrap(), "keep");
        wb.undo().unwrap();
        assert!(!bold(&wb, 0, 5, 1) && bold(&wb, 0, 3, 3));
    }

    #[test]
    fn merges_repeat_but_never_drop_a_second_value() {
        let mut wb = Workbook::new().unwrap();
        wb.merge(0, r(1, 1, 1, 2), false).unwrap();
        wb.set_input(0, 4, 1, "1").unwrap();
        wb.set_input(0, 4, 2, "2").unwrap();
        wb.paint_format(0, r(1, 1, 1, 2), 0, r(3, 1, 4, 2)).unwrap();
        let merged = |wb: &Workbook| wb.um.get_merged_cells(0).unwrap().len();
        assert_eq!(merged(&wb), 2);
        assert_eq!(wb.input(0, 4, 2).unwrap(), "2");
        wb.undo().unwrap();
        assert_eq!(merged(&wb), 1);
        // Painting a plain cell over a merge splits it.
        wb.paint_format(0, r(9, 9, 9, 9), 0, r(1, 1, 1, 2)).unwrap();
        assert_eq!(merged(&wb), 0);
    }

    #[test]
    fn whole_columns_carry_widths_and_styles() {
        let mut wb = Workbook::new().unwrap();
        let other = wb.add_sheet().unwrap();
        wb.set_column_width(0, 1, 1, 150.0).unwrap();
        wb.set_style(0, r(1, 1, LAST_ROW, 1), "font.b", "true").unwrap();
        wb.set_input(other, 7, 3, "x").unwrap();
        let (painted, _) = wb.paint_format(0, r(1, 1, LAST_ROW, 1), other, r(1, 3, 1, 3)).unwrap();
        assert_eq!(painted, r(1, 3, LAST_ROW, 3));
        assert_eq!(wb.col_px(other, 3), 150.0);
        assert!(bold(&wb, other, 7, 3) && bold(&wb, other, 500, 3));
        wb.undo().unwrap();
        assert!(!bold(&wb, other, 7, 3) && !bold(&wb, other, 500, 3));
        assert!(wb.col_px(other, 3) < 150.0);
    }

    #[test]
    fn conditional_formatting_follows() {
        let mut wb = Workbook::new().unwrap();
        for row in 1..=4 {
            wb.set_input(0, row, 1, "1").unwrap();
            wb.set_input(0, row, 2, "1").unwrap();
        }
        wb.set_input(0, 3, 3, "10").unwrap();
        wb.um
            .add_conditional_formatting(
                0,
                "A1:A2",
                serde_json::from_value(serde_json::json!({
                    "type": "Formula", "formula": "=B1>0", "format": {}, "stop_if_true": false
                }))
                .unwrap(),
            )
            .unwrap();
        // Same sheet: the rule's range grows.
        wb.paint_format(0, r(1, 1, 1, 1), 0, r(3, 1, 4, 1)).unwrap();
        let ranges = |wb: &Workbook, s: u32| -> Vec<(String, CfRule)> {
            let ws = wb.model().workbook.worksheet(s).unwrap();
            ws.conditional_formatting.iter().map(|c| (c.range.clone(), c.cf_rule.clone())).collect()
        };
        assert_eq!(ranges(&wb, 0)[0].0, "A1:A2 A3:A4");
        // Painting above the anchor keeps the meaning: C1 looks at D1.
        wb.paint_format(0, r(3, 1, 3, 1), 0, r(1, 3, 1, 3)).unwrap();
        let (range, rule) = ranges(&wb, 0).remove(0);
        assert_eq!(range, "A1:A2 A3:A4 C1");
        assert!(matches!(rule, CfRule::Formula { ref formula, .. } if formula.ends_with("B1>0")), "{rule:?}");
        // Another sheet: the rule is copied with its references moved.
        let other = wb.add_sheet().unwrap();
        wb.paint_format(0, r(1, 1, 2, 1), other, r(5, 3, 5, 3)).unwrap();
        let (range, rule) = ranges(&wb, other).remove(0);
        assert_eq!(range, "C5:C6");
        assert!(matches!(rule, CfRule::Formula { ref formula, .. } if formula.ends_with("D5>0")), "{rule:?}");
        // A plain source removes the rule from the target.
        wb.paint_format(0, r(9, 9, 9, 9), other, r(5, 3, 6, 3)).unwrap();
        assert!(ranges(&wb, other).is_empty());
        wb.undo().unwrap();
        assert_eq!(ranges(&wb, other).len(), 1);
        assert_eq!(wb.value(0, 3, 3).unwrap(), Scalar::Number(10.0));
    }
}
