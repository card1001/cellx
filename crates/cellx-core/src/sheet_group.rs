//! 시트 그룹 (Excel's grouped worksheets): one edit applied to the same cells
//! of several sheets as a single undo step with one recalculation. If any
//! sheet refuses (protection, a data table…), nothing changes anywhere.
//!
//! The group itself is view state: the UI passes the sheets with every edit,
//! so nothing stays grouped behind the user's back and nothing is saved.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cell_move::ShiftHow;
use crate::error::{CellxError, Result};
use crate::fill_series::SeriesOptions;
use crate::multi_range::{ClearWhat, FormatChange, LineEdit};
use crate::objects::{PasteSpecial, PasteWhat};
use crate::paste::PasteTable;
use ironcalc_base::types::TextRun;
use crate::refs::Axis;
use crate::sheetopts::PageSetup;
use crate::workbook::{CellRange, RecalcStats, Workbook};

const CUT: &str = "시트 그룹에는 잘라낸 셀을 붙여넣을 수 없습니다. 복사한 뒤 붙여넣거나 시트 그룹을 해제하세요.";

/// 채우기 → 시트 그룹: what goes from the active sheet to the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FillAcross {
    All,
    Contents,
    Formats,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageBreakEdit {
    Insert,
    Remove,
    Reset,
}

/// An edit that works on a group of sheets.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum GroupEdit {
    SetCell { row: i32, col: i32, input: String },
    SetCells { cells: Vec<(i32, i32, String)> },
    /// Text whose parts have their own fonts (서식 있는 텍스트).
    SetRichText { row: i32, col: i32, runs: Vec<TextRun> },
    FillRanges { ranges: Vec<CellRange>, row: i32, col: i32, input: String },
    Clear { ranges: Vec<CellRange>, what: ClearWhat },
    Format { ranges: Vec<CellRange>, change: FormatChange },
    SetStyle { range: CellRange, path: String, value: String },
    SetBorder { range: CellRange, kind: String, style: String, color: String },
    Merge { range: CellRange, center: bool },
    Unmerge { range: CellRange },
    CellStyle { ranges: Vec<CellRange>, name: String },
    InsertCheckboxes { ranges: Vec<CellRange> },
    ToggleCheckboxes { ranges: Vec<CellRange> },
    Paste { row: i32, col: i32, text: String, internal: bool },
    PasteSpecial { row: i32, col: i32, options: PasteSpecial },
    /// A table from another program's HTML clipboard.
    PasteTable { row: i32, col: i32, table: PasteTable },
    /// The source stays on `source_sheet`; every grouped sheet is painted.
    PaintFormat { source_sheet: u32, source: CellRange, target: CellRange },
    AutoFill { source: CellRange, target: CellRange },
    CopyFill { source: CellRange, target: CellRange },
    FillSeries { range: CellRange, options: SeriesOptions },
    Lines { rows: bool, ranges: Vec<CellRange>, change: LineEdit },
    InsertRows { at: i32, count: i32 },
    DeleteRows { at: i32, count: i32 },
    InsertColumns { at: i32, count: i32 },
    DeleteColumns { at: i32, count: i32 },
    /// 셀 삽입·삭제 (셀 밀기).
    MoveCells { ranges: Vec<CellRange>, insert: bool, how: ShiftHow },
    ColumnWidth { c0: i32, c1: i32, px: f64 },
    RowHeight { r0: i32, r1: i32, px: f64 },
    Hidden { rows: bool, from: i32, to: i32, hidden: bool },
    ReplaceAll { find: String, replace: String, match_case: bool, whole_cell: bool },
    ReplaceInCell { row: i32, col: i32, find: String, replace: String, match_case: bool, whole_cell: bool },
    PageSetup { setup: Box<PageSetup> },
    PageBreak { kind: PageBreakEdit, row: i32, col: i32 },
    FillAcross { range: CellRange, what: FillAcross },
}

#[derive(Serialize, Debug, Clone, Default)]
pub struct GroupOutcome {
    pub stats: RecalcStats,
    /// Cells replaced (all sheets), or filled by a series on the active sheet.
    pub count: usize,
    /// What the format painter painted.
    pub range: Option<CellRange>,
}

/// 시트 탭 commands on every sheet of a group.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum GroupTabs {
    Delete,
    /// Before the sheet now at `before` (the sheet count: to the end).
    Move { before: u32 },
    Copy { before: u32 },
    Hide,
    Color { color: Option<String> },
}

impl Workbook {
    /// The group in edit order, the active sheet last.
    fn group_order(&self, sheets: &[u32], active: u32) -> Result<Vec<u32>> {
        let count = self.sheet_names().len() as u32;
        let mut order: Vec<u32> = sheets.to_vec();
        order.sort_unstable();
        order.dedup();
        if let Some(bad) = order.iter().find(|s| **s >= count) {
            return Err(CellxError::Calc(format!("시트가 없습니다: {bad}")));
        }
        if !order.contains(&active) {
            return Err(CellxError::Calc("활성 시트가 시트 그룹에 없습니다".into()));
        }
        order.retain(|s| *s != active);
        order.push(active);
        Ok(order)
    }

    /// Applies `edit` to every sheet of `sheets` as one action.
    pub fn group_edit(&mut self, sheets: &[u32], active: u32, edit: &GroupEdit) -> Result<GroupOutcome> {
        let order = self.group_order(sheets, active)?;
        let cut = self.clipboard.as_ref().is_some_and(|c| c.cut);
        match edit {
            GroupEdit::Paste { text, internal, .. } if cut => {
                let same = |s: &str| s.replace("\r\n", "\n").trim_end_matches('\n').to_string();
                if *internal || self.clipboard.as_ref().is_some_and(|c| same(c.clip.csv()) == same(text)) {
                    return Err(CellxError::Calc(CUT.into()));
                }
            }
            GroupEdit::PasteSpecial { options, .. } if matches!(options.what, PasteWhat::Comments | PasteWhat::Validation) => {
                return Err(CellxError::Calc("시트 그룹에는 메모와 데이터 유효성을 붙여넣을 수 없습니다. 시트 그룹을 해제하세요.".into()));
            }
            GroupEdit::PasteSpecial { .. } if cut => return Err(CellxError::Calc(CUT.into())),
            _ => {}
        }
        let mut out = GroupOutcome::default();
        let stats = self.as_one_step(|wb| {
            match edit {
                GroupEdit::FillAcross { range, what } => wb.fill_across(&order, active, *range, *what)?,
                GroupEdit::PageSetup { setup } => wb.group_page_setup(&order, active, setup)?,
                _ => {
                    for &sheet in &order {
                        wb.one_of_group(sheet, sheet == active, edit, &mut out)?;
                    }
                }
            }
            Ok(())
        })?;
        out.stats = stats;
        Ok(out)
    }

    fn one_of_group(&mut self, sheet: u32, active: bool, edit: &GroupEdit, out: &mut GroupOutcome) -> Result<()> {
        use GroupEdit as E;
        match edit {
            E::SetCell { row, col, input } => drop(self.set_input(sheet, *row, *col, input)?),
            E::SetCells { cells } => drop(self.set_inputs(sheet, cells)?),
            E::SetRichText { row, col, runs } => drop(self.set_rich_text(sheet, *row, *col, runs.clone())?),
            E::FillRanges { ranges, row, col, input } => drop(self.fill_ranges(sheet, ranges, (*row, *col), input)?),
            E::Clear { ranges, what } => drop(self.clear_ranges(sheet, ranges, *what)?),
            E::Format { ranges, change } => drop(self.format_ranges(sheet, ranges, change)?),
            E::SetStyle { range, path, value } => drop(self.set_style(sheet, *range, path, value)?),
            E::SetBorder { range, kind, style, color } => drop(self.set_border(sheet, *range, kind, style, color)?),
            E::Merge { range, center } => drop(self.merge(sheet, *range, *center)?),
            E::Unmerge { range } => drop(self.unmerge(sheet, *range)?),
            E::CellStyle { ranges, name } => drop(self.apply_cell_style(sheet, ranges, name)?),
            E::InsertCheckboxes { ranges } => drop(self.insert_checkboxes(sheet, ranges)?),
            E::ToggleCheckboxes { ranges } => drop(self.toggle_checkboxes(sheet, ranges)?),
            E::Paste { row, col, text, internal } => drop(self.paste_with(sheet, *row, *col, text, *internal)?),
            E::PasteSpecial { row, col, options } => drop(self.paste_special(sheet, *row, *col, *options)?),
            E::PasteTable { row, col, table } => drop(self.paste_table(sheet, *row, *col, table)?),
            E::PaintFormat { source_sheet, source, target } => {
                let (painted, _) = self.paint_format(*source_sheet, *source, sheet, *target)?;
                if active {
                    out.range = Some(painted);
                }
            }
            E::AutoFill { source, target } => drop(self.auto_fill(sheet, *source, *target)?),
            E::CopyFill { source, target } => drop(self.copy_fill(sheet, *source, *target)?),
            E::FillSeries { range, options } => {
                let filled = self.fill_series(sheet, *range, options)?.filled;
                if active {
                    out.count = filled;
                }
            }
            E::Lines { rows, ranges, change } => {
                let axis = if *rows { Axis::Row } else { Axis::Column };
                drop(self.edit_lines(sheet, axis, ranges, *change)?)
            }
            E::InsertRows { at, count } => drop(self.insert_rows(sheet, *at, *count)?),
            E::DeleteRows { at, count } => drop(self.delete_rows(sheet, *at, *count)?),
            E::InsertColumns { at, count } => drop(self.insert_columns(sheet, *at, *count)?),
            E::DeleteColumns { at, count } => drop(self.delete_columns(sheet, *at, *count)?),
            E::MoveCells { ranges, insert, how } => drop(self.move_cells(sheet, ranges, *insert, *how)?),
            E::ColumnWidth { c0, c1, px } => self.set_column_width(sheet, *c0, *c1, *px)?,
            E::RowHeight { r0, r1, px } => self.set_row_height(sheet, *r0, *r1, *px)?,
            E::Hidden { rows, from, to, hidden } => {
                let axis = if *rows { Axis::Row } else { Axis::Column };
                self.set_hidden(sheet, axis, *from, *to, *hidden)?
            }
            E::ReplaceAll { find, replace, match_case, whole_cell } => {
                out.count += self.replace_all(Some(sheet), find, replace, *match_case, *whole_cell)?.0;
            }
            E::ReplaceInCell { row, col, find, replace, match_case, whole_cell } => {
                if self.replace_in_cell(sheet, *row, *col, find, replace, *match_case, *whole_cell)? {
                    out.count += 1;
                }
            }
            E::PageBreak { kind, row, col } => match kind {
                PageBreakEdit::Insert => self.insert_page_break(sheet, *row, *col)?,
                PageBreakEdit::Remove => self.remove_page_break(sheet, *row, *col)?,
                PageBreakEdit::Reset => self.reset_page_breaks(sheet)?,
            },
            E::PageSetup { .. } | E::FillAcross { .. } => unreachable!("handled for the whole group"),
        }
        Ok(())
    }

    /// The active sheet takes `setup`; the others take only the settings it
    /// changes, so their own headers, print areas and titles stay.
    fn group_page_setup(&mut self, order: &[u32], active: u32, setup: &PageSetup) -> Result<()> {
        let json = |p: &PageSetup| serde_json::to_value(p).map_err(|e| CellxError::Calc(e.to_string()));
        let before = json(&self.page_setup(active))?;
        let after = json(setup)?;
        let (Value::Object(before), Value::Object(after)) = (before, after) else { return Ok(()) };
        let changed: Vec<&String> = after.keys().filter(|k| *k != "sheet" && before.get(*k) != after.get(*k)).collect();
        for &sheet in order {
            let mut next = if sheet == active {
                setup.clone()
            } else {
                let mut own = json(&self.page_setup(sheet))?;
                for k in &changed {
                    own[k.as_str()] = after[k.as_str()].clone();
                }
                serde_json::from_value(own).map_err(|e| CellxError::Calc(e.to_string()))?
            };
            next.sheet = sheet;
            self.set_page_setup(next)?;
        }
        Ok(())
    }

    /// 채우기 → 시트 그룹: the active sheet's `range` goes to the same cells of
    /// the other grouped sheets.
    fn fill_across(&mut self, order: &[u32], active: u32, range: CellRange, what: FillAcross) -> Result<()> {
        let r = range.normalized();
        for &sheet in order.iter().filter(|s| **s != active) {
            if what != FillAcross::Contents {
                self.paint_format(active, r, sheet, r)?;
            }
            if what == FillAcross::Formats {
                continue;
            }
            // Only cells either sheet uses, so whole rows and columns stay cheap.
            let mut cells = std::collections::BTreeSet::new();
            for s in [active, sheet] {
                let used = self.model().workbook.worksheet(s)?.sheet_data.cells();
                cells.extend(used.map(|(row, col, _)| (row, col)).filter(|(row, col)| r.contains(*row, *col)));
                cells.extend(self.bridges.keys().filter(|(bs, row, col)| *bs == s && r.contains(*row, *col)).map(|(_, row, col)| (*row, *col)));
            }
            for (row, col) in cells {
                let input = self.input(active, row, col)?;
                let rich = self.model().rich_index(active, row, col);
                if self.input(sheet, row, col)? != input {
                    self.write_input(sheet, row, col, &input, true)?;
                }
                // The fonts of a text's parts are part of its contents.
                self.follow_runs(sheet, row, col, rich)?;
            }
        }
        Ok(())
    }

    /// 삭제·이동·복사·숨기기·탭 색 for every sheet of the group, as one action.
    pub fn group_tabs(&mut self, sheets: &[u32], op: &GroupTabs) -> Result<()> {
        let names = self.sheet_names();
        let mut order: Vec<u32> = sheets.to_vec();
        order.sort_unstable();
        order.dedup();
        let grouped: Vec<String> = order
            .iter()
            .map(|s| names.get(*s as usize).cloned().ok_or_else(|| CellxError::Calc(format!("시트가 없습니다: {s}"))))
            .collect::<Result<_>>()?;
        if matches!(op, GroupTabs::Delete | GroupTabs::Hide) {
            let left = self.sheet_tabs().iter().enumerate().any(|(i, t)| !t.hidden && !order.contains(&(i as u32)));
            if !left {
                return Err(CellxError::Calc("통합 문서에는 표시되는 시트가 하나 이상 있어야 합니다".into()));
            }
        }
        self.as_one_step(|wb| {
            let at = |wb: &Workbook, name: &str| wb.sheet_names().iter().position(|n| n == name).map(|i| i as u32);
            let gone = || CellxError::Calc("시트를 찾을 수 없습니다".into());
            match op {
                GroupTabs::Delete => {
                    for &s in order.iter().rev() {
                        wb.delete_sheet(s)?;
                    }
                }
                GroupTabs::Hide => {
                    for &s in &order {
                        wb.set_sheet_hidden(s, true)?;
                    }
                }
                GroupTabs::Color { color } => {
                    for &s in &order {
                        wb.set_sheet_color(s, color.clone())?;
                    }
                }
                GroupTabs::Move { before } | GroupTabs::Copy { before } => {
                    let anchor = names.iter().skip(*before as usize).find(|n| !grouped.contains(n));
                    // Copying keeps the sheets where they are, so a grouped one can be the anchor.
                    let copy = matches!(op, GroupTabs::Copy { .. });
                    let anchor = if copy { names.get(*before as usize) } else { anchor };
                    for name in &grouped {
                        let from = at(wb, name).ok_or_else(gone)?;
                        let target = match anchor {
                            Some(a) => Some(at(wb, a).ok_or_else(gone)?),
                            None => None,
                        };
                        let count = wb.sheet_names().len() as u32;
                        if copy {
                            wb.copy_sheet(from, target.unwrap_or(count))?;
                        } else {
                            let to = match target {
                                Some(t) if from < t => t - 1,
                                Some(t) => t,
                                None => count - 1,
                            };
                            wb.move_sheet(from, to)?;
                        }
                    }
                }
            }
            Ok(())
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(r0: i32, c0: i32, r1: i32, c1: i32) -> CellRange {
        CellRange { r0, c0, r1, c1 }
    }

    fn three() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        wb.add_sheet().unwrap();
        wb.add_sheet().unwrap();
        wb
    }

    fn inputs(wb: &Workbook, row: i32, col: i32) -> Vec<String> {
        (0..wb.sheet_names().len() as u32).map(|s| wb.input(s, row, col).unwrap()).collect()
    }

    impl Workbook {
        fn style_of(&self, sheet: u32, row: i32, col: i32) -> String {
            format!("{:?}", self.um.get_cell_style(sheet, row, col).unwrap())
        }
    }

    fn set(row: i32, col: i32, input: &str) -> GroupEdit {
        GroupEdit::SetCell { row, col, input: input.into() }
    }

    #[test]
    fn an_edit_reaches_the_group_only_and_undoes_in_one_step() {
        let mut wb = three();
        wb.set_input(0, 1, 2, "2").unwrap();
        wb.set_input(2, 1, 2, "5").unwrap();
        wb.group_edit(&[0, 2], 2, &set(1, 1, "=B1*10")).unwrap();
        assert_eq!(inputs(&wb, 1, 1), ["=B1*10", "", "=B1*10"]);
        assert_eq!(wb.value(0, 1, 1).unwrap(), crate::value::Scalar::Number(20.0));
        assert_eq!(wb.value(2, 1, 1).unwrap(), crate::value::Scalar::Number(50.0));
        wb.undo().unwrap();
        assert_eq!(inputs(&wb, 1, 1), ["", "", ""]);
        wb.redo().unwrap();
        assert_eq!(inputs(&wb, 1, 1), ["=B1*10", "", "=B1*10"]);
    }

    #[test]
    fn one_protected_sheet_refuses_for_all() {
        let mut wb = three();
        for s in 0..3 {
            wb.set_input(s, 1, 1, "old").unwrap();
        }
        wb.protect_sheet(1, None, Default::default()).unwrap();
        assert!(wb.group_edit(&[0, 1, 2], 0, &set(1, 1, "new")).is_err());
        assert!(wb.group_edit(&[0, 1, 2], 0, &GroupEdit::InsertRows { at: 1, count: 1 }).is_err());
        assert_eq!(inputs(&wb, 1, 1), ["old", "old", "old"]);
    }

    #[test]
    fn rows_sizes_and_replace_apply_to_each_sheet() {
        let mut wb = three();
        for s in 0..3 {
            wb.set_input(s, 1, 1, "abc").unwrap();
        }
        wb.group_edit(&[0, 1], 0, &GroupEdit::InsertRows { at: 1, count: 1 }).unwrap();
        assert_eq!(inputs(&wb, 2, 1), ["abc", "abc", ""]);
        let out = wb
            .group_edit(&[0, 1], 0, &GroupEdit::ReplaceAll { find: "b".into(), replace: "B".into(), match_case: true, whole_cell: false })
            .unwrap();
        assert_eq!(out.count, 2);
        assert_eq!(inputs(&wb, 2, 1), ["aBc", "aBc", ""]);
    }

    #[test]
    fn page_setup_keeps_what_was_not_changed() {
        let mut wb = three();
        let mut other = wb.page_setup(1);
        other.header = ["B".into(), String::new(), String::new()];
        wb.set_page_setup(other).unwrap();
        let mut setup = wb.page_setup(0);
        setup.landscape = true;
        wb.group_edit(&[0, 1], 0, &GroupEdit::PageSetup { setup: Box::new(setup) }).unwrap();
        assert!(wb.page_setup(0).landscape && wb.page_setup(1).landscape);
        assert!(!wb.page_setup(2).landscape);
        assert_eq!(wb.page_setup(1).header[0], "B");
    }

    #[test]
    fn a_cut_is_not_pasted_into_a_group() {
        let mut wb = three();
        wb.set_input(0, 1, 1, "x").unwrap();
        let text = wb.copy(0, r(1, 1, 1, 1), true).unwrap();
        assert!(wb.group_edit(&[0, 1], 0, &GroupEdit::Paste { row: 3, col: 1, text: text.clone(), internal: true }).is_err());
        let text = wb.copy(0, r(1, 1, 1, 1), false).unwrap();
        wb.group_edit(&[0, 1], 0, &GroupEdit::Paste { row: 3, col: 1, text, internal: true }).unwrap();
        assert_eq!(inputs(&wb, 3, 1), ["x", "x", ""]);
    }

    #[test]
    fn fill_across_copies_contents_and_formats() {
        let mut wb = three();
        wb.set_input(0, 1, 1, "1").unwrap();
        wb.set_input(0, 1, 2, "=A1+1").unwrap();
        wb.set_style(0, r(1, 1, 1, 1), "font.b", "true").unwrap();
        wb.set_input(1, 2, 1, "stale").unwrap();
        wb.group_edit(&[0, 1], 0, &GroupEdit::FillAcross { range: r(1, 1, 2, 2), what: FillAcross::Contents }).unwrap();
        assert_eq!(inputs(&wb, 1, 2), ["=A1+1", "=A1+1", ""]);
        assert_eq!(inputs(&wb, 2, 1), ["", "", ""]);
        assert!(!wb.detail(1, 1, 1).unwrap().style.bold);
        wb.group_edit(&[0, 1], 0, &GroupEdit::FillAcross { range: r(1, 1, 2, 2), what: FillAcross::All }).unwrap();
        assert!(wb.detail(1, 1, 1).unwrap().style.bold);
        assert!(!wb.detail(2, 1, 1).unwrap().style.bold);
    }

    #[test]
    fn letter_and_cell_formats_reach_every_sheet_in_one_step() {
        let mut wb = three();
        let runs: Vec<TextRun> = serde_json::from_str(r#"[{"text":"ab","font":{"b":true}},{"text":"cd"}]"#).unwrap();
        wb.group_edit(&[0, 1], 0, &GroupEdit::SetRichText { row: 1, col: 1, runs }).unwrap();
        let rich = |wb: &Workbook, s: u32| wb.detail(s, 1, 1).unwrap().runs.is_some();
        assert!(rich(&wb, 0) && rich(&wb, 1) && !rich(&wb, 2));
        wb.undo().unwrap();
        assert_eq!(inputs(&wb, 1, 1), ["", "", ""]);
        wb.redo().unwrap();
        assert!(rich(&wb, 1));

        // 채우기 → 시트 그룹 takes the fonts of the letters along.
        wb.group_edit(&[0, 2], 0, &GroupEdit::FillAcross { range: r(1, 1, 1, 1), what: FillAcross::Contents }).unwrap();
        assert!(rich(&wb, 2));

        for (path, value) in [("alignment.horizontal", "distributed"), ("alignment.indent", "2"), ("alignment.text_rotation", "45")] {
            let before = wb.style_of(2, 3, 3);
            wb.group_edit(&[0, 2], 0, &GroupEdit::SetStyle { range: r(3, 3, 3, 3), path: path.into(), value: value.into() }).unwrap();
            assert_eq!(wb.style_of(0, 3, 3), wb.style_of(2, 3, 3), "{path}");
            assert_ne!(wb.style_of(2, 3, 3), before, "{path}");
            assert_eq!(wb.style_of(1, 3, 3), before, "{path}");
            wb.undo().unwrap();
            assert_eq!(wb.style_of(2, 3, 3), before, "{path}");
        }
    }

    #[test]
    fn tabs_move_copy_delete_together() {
        let mut wb = three();
        let names = wb.sheet_names();
        wb.group_tabs(&[0, 1], &GroupTabs::Move { before: 3 }).unwrap();
        assert_eq!(wb.sheet_names(), [names[2].clone(), names[0].clone(), names[1].clone()]);
        wb.undo().unwrap();
        assert_eq!(wb.sheet_names(), names);
        wb.group_tabs(&[0, 2], &GroupTabs::Copy { before: 0 }).unwrap();
        assert_eq!(wb.sheet_names().len(), 5);
        assert_eq!(wb.sheet_names()[2], names[0]);
        wb.undo().unwrap();
        assert_eq!(wb.sheet_names(), names);
        assert!(wb.group_tabs(&[0, 1, 2], &GroupTabs::Delete).is_err());
        assert!(wb.group_tabs(&[0, 1, 2], &GroupTabs::Hide).is_err());
        wb.group_tabs(&[0, 2], &GroupTabs::Delete).unwrap();
        assert_eq!(wb.sheet_names(), [names[1].clone()]);
        wb.undo().unwrap();
        assert_eq!(wb.sheet_names(), names);
    }

    /// The JSON `sheetGroup.ts` sends.
    #[test]
    fn reads_the_edits_the_screen_sends() {
        let range = r#"{"r0":1,"c0":1,"r1":2,"c1":2}"#;
        let mut edits: Vec<String> = [
            r#""op":"set_cell","row":1,"col":1,"input":"x""#,
            r#""op":"set_cells","cells":[[1,1,"x"]]"#,
            r#""op":"set_rich_text","row":1,"col":1,"runs":[{"text":"a","font":{"b":true}},{"text":"b"}]"#,
            r#""op":"replace_all","find":"a","replace":"b","match_case":false,"whole_cell":false"#,
            r#""op":"replace_in_cell","row":1,"col":1,"find":"a","replace":"b","match_case":false,"whole_cell":false"#,
            r#""op":"paste","row":1,"col":1,"text":"x","internal":true"#,
            r#""op":"paste_special","row":1,"col":1,"options":{"what":"All","op":"None","skip_blanks":false,"transpose":false}"#,
            r#""op":"insert_rows","at":1,"count":1"#,
            r#""op":"delete_columns","at":1,"count":1"#,
            r#""op":"column_width","c0":1,"c1":2,"px":80"#,
            r#""op":"row_height","r0":1,"r1":2,"px":20.5"#,
            r#""op":"hidden","rows":true,"from":1,"to":2,"hidden":true"#,
            r#""op":"page_break","kind":"insert","row":2,"col":1"#,
            r#""op":"paste_table","row":1,"col":1,"table":{"rows":1,"cols":1,"cells":[{"r":0,"c":0,"text":"x"}],"merges":[]}"#,
        ]
        .map(String::from)
        .to_vec();
        for (op, rest) in [
            ("fill_ranges", r#""ranges":[R],"row":1,"col":1,"input":"x""#),
            ("clear", r#""ranges":[R],"what":"contents""#),
            ("format", r#""ranges":[R],"change":{"locked":true}"#),
            ("set_style", r#""range":R,"path":"font.b","value":"true""#),
            ("set_border", r##""range":R,"kind":"All","style":"thin","color":"#000000""##),
            ("merge", r#""range":R,"center":true"#),
            ("unmerge", r#""range":R"#),
            ("cell_style", r#""ranges":[R],"name":"n""#),
            ("insert_checkboxes", r#""ranges":[R]"#),
            ("toggle_checkboxes", r#""ranges":[R]"#),
            ("paint_format", r#""source_sheet":0,"source":R,"target":R"#),
            ("auto_fill", r#""source":R,"target":R"#),
            ("copy_fill", r#""source":R,"target":R"#),
            ("lines", r#""rows":true,"ranges":[R],"change":"insert""#),
            ("lines", r#""rows":false,"ranges":[R],"change":{"size":30}"#),
            ("fill_across", r#""range":R,"what":"all""#),
        ] {
            edits.push(format!(r#""op":"{op}",{}"#, rest.replace('R', range)));
        }
        for e in edits {
            serde_json::from_str::<GroupEdit>(&format!("{{{e}}}")).unwrap_or_else(|x| panic!("{e}: {x}"));
        }
        for t in [r#"{"op":"delete"}"#, r#"{"op":"move","before":1}"#, r#"{"op":"copy","before":0}"#, r#"{"op":"hide"}"#, r#"{"op":"color","color":null}"#] {
            serde_json::from_str::<GroupTabs>(t).unwrap_or_else(|x| panic!("{t}: {x}"));
        }
    }
}
