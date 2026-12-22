//! 확인란 셀 (삽입 → 확인란): a boolean whose cell format draws it as a
//! checkbox. The format is part of the cell style, so copy, fill, format
//! painter, sort and row insertion carry it; xlsx stores it in Excel's
//! feature property bag.

use ironcalc_base::cell::CellValue;

use crate::multi_range::RangeSet;
use crate::refs::{LAST_COL, LAST_ROW};
use crate::sheetopts::Guard;
use crate::workbook::{CellRange, RecalcStats, Workbook};
use crate::{CellxError, Result};

/// The most cells one insertion turns into checkboxes.
const MAX_INSERT: i64 = 100_000;
/// Above this many cells a range is searched through its used cells only.
const DENSE_AREA: i64 = 200_000;

fn cell_range(row: i32, col: i32) -> CellRange {
    CellRange { r0: row, c0: col, r1: row, c1: col }
}

impl Workbook {
    /// Whether the cell's format is a checkbox.
    pub(crate) fn has_checkbox_format(&self, sheet: u32, row: i32, col: i32) -> bool {
        let styles = &self.model().workbook.styles;
        self.model()
            .get_cell_style_index(sheet, row, col)
            .is_ok_and(|i| styles.cell_xfs.get(i as usize).is_some_and(|xf| xf.checkbox))
    }

    fn any_checkbox_format(&self) -> bool {
        self.model().workbook.styles.cell_xfs.iter().any(|xf| xf.checkbox)
    }

    /// The checkboxes of the ranges a user can set, each once: `(row, col,
    /// checked)`. A formula's box only shows its result, so it is not one.
    fn entered_checkboxes(&self, sheet: u32, ranges: &[CellRange]) -> Result<Vec<(i32, i32, bool)>> {
        if !self.any_checkbox_format() {
            return Ok(Vec::new());
        }
        let ws = self.model().workbook.worksheet(sheet)?;
        let set = RangeSet::new(ranges);
        let positions: Vec<(i32, i32)> = if set.area() > DENSE_AREA {
            ws.sheet_data.cells().map(|(r, c, _)| (r, c)).filter(|(r, c)| set.contains(*r, *c)).collect()
        } else {
            set.cells().collect()
        };
        let mut boxes = Vec::new();
        for (row, col) in positions {
            if ws.cell(row, col).is_none() || !self.has_checkbox_format(sheet, row, col) {
                continue;
            }
            let CellValue::Boolean(checked) = self.model().get_cell_value_by_index(sheet, row, col)? else { continue };
            if !self.input(sheet, row, col)?.starts_with('=') {
                boxes.push((row, col, checked));
            }
        }
        Ok(boxes)
    }

    /// 삽입 → 확인란: every cell of the ranges gets the checkbox format, blank
    /// ones become FALSE, and other contents stay. Whole rows and columns stop
    /// at the used part of the sheet. One undo step.
    pub fn insert_checkboxes(&mut self, sheet: u32, ranges: &[CellRange]) -> Result<RecalcStats> {
        let (last_row, last_col) = self.dimensions(sheet)?;
        let ranges: Vec<CellRange> = ranges
            .iter()
            .map(|r| {
                let mut r = r.normalized();
                if r.r0 == 1 && r.r1 == LAST_ROW {
                    r.r1 = last_row.max(1);
                }
                if r.c0 == 1 && r.c1 == LAST_COL {
                    r.c1 = last_col.max(1);
                }
                r
            })
            .collect();
        let set = RangeSet::new(&ranges);
        if set.area() > MAX_INSERT {
            return Err(CellxError::Calc(format!("확인란은 한 번에 {MAX_INSERT}개 셀까지 넣을 수 있습니다")));
        }
        // The cells a merge hides hold nothing.
        let merged: Vec<CellRange> = self
            .um
            .get_merged_cells(sheet)?
            .into_iter()
            .map(|m| CellRange { r0: m.row, c0: m.column, r1: m.row + m.height - 1, c1: m.column + m.width - 1 })
            .collect();
        self.as_one_step(|wb| {
            for r in &ranges {
                wb.set_style(sheet, *r, "checkbox", "true")?;
            }
            for (row, col) in set.cells() {
                if merged.iter().any(|m| m.contains(row, col) && (m.r0, m.c0) != (row, col)) {
                    continue;
                }
                let blank = matches!(wb.model().get_cell_value_by_index(sheet, row, col)?, CellValue::None)
                    && wb.input(sheet, row, col)?.is_empty();
                if blank {
                    wb.write_input(sheet, row, col, "FALSE", true)?;
                }
            }
            Ok(())
        })
    }

    /// A click on a box, or Space on a selection: all its checkboxes get the
    /// same value — unchecked when every one was checked, checked otherwise.
    /// Locked cells of a protected sheet stay as they are. One undo step.
    pub fn toggle_checkboxes(&mut self, sheet: u32, ranges: &[CellRange]) -> Result<RecalcStats> {
        let mut boxes = self.entered_checkboxes(sheet, ranges)?;
        let found = !boxes.is_empty();
        boxes.retain(|(row, col, _)| self.guard(sheet, cell_range(*row, *col), Guard::Content).is_ok());
        if boxes.is_empty() {
            if found {
                // The protection message.
                for r in ranges {
                    self.guard(sheet, *r, Guard::Content)?;
                }
            }
            return Ok(RecalcStats::default());
        }
        let target = !boxes.iter().all(|b| b.2);
        let text = if target { "TRUE" } else { "FALSE" };
        self.as_one_step(|wb| {
            for (row, col, _) in boxes.iter().filter(|b| b.2 != target) {
                wb.write_input(sheet, *row, *col, text, true)?;
            }
            Ok(())
        })
    }

    /// The Delete key over ranges: with a checked box among them every box is
    /// unchecked; boxes that are all unchecked are removed. Everything else is
    /// cleared as usual. One undo step.
    pub(crate) fn clear_contents_ranges(&mut self, sheet: u32, ranges: &[CellRange]) -> Result<RecalcStats> {
        let boxes = self.entered_checkboxes(sheet, ranges)?;
        let any_checked = boxes.iter().any(|b| b.2);
        self.as_one_step(|wb| {
            for r in ranges {
                wb.clear_cells(sheet, *r)?;
            }
            for (row, col, _) in &boxes {
                if any_checked {
                    wb.write_input(sheet, *row, *col, "FALSE", true)?;
                } else if wb.guard(sheet, cell_range(*row, *col), Guard::FormatCells).is_ok() {
                    wb.set_style(sheet, cell_range(*row, *col), "checkbox", "false")?;
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datatools::SortKey;
    use crate::multi_range::ClearWhat;
    use crate::value::Scalar;

    fn r(r0: i32, c0: i32, r1: i32, c1: i32) -> CellRange {
        CellRange { r0, c0, r1, c1 }
    }

    /// What the grid draws: `Some(checked)` for a box.
    fn boxed(wb: &Workbook, row: i32, col: i32) -> Option<bool> {
        wb.viewport(0, row, col, row, col).unwrap().cells.first().and_then(|c| c.checkbox)
    }

    #[test]
    fn inserting_fills_blanks_and_leaves_other_values() {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 2, 1, "abc").unwrap();
        wb.set_input(0, 3, 1, "TRUE").unwrap();
        wb.insert_checkboxes(0, &[r(1, 1, 3, 1), r(1, 3, 1, 3)]).unwrap();
        assert_eq!(boxed(&wb, 1, 1), Some(false));
        assert_eq!(boxed(&wb, 1, 3), Some(false));
        assert_eq!(boxed(&wb, 2, 1), None);
        assert_eq!(wb.input(0, 2, 1).unwrap(), "abc");
        assert_eq!(boxed(&wb, 3, 1), Some(true));
        wb.set_input(0, 1, 5, "=COUNTIF(A:A,TRUE)").unwrap();
        assert_eq!(wb.value(0, 1, 5).unwrap(), Scalar::Number(1.0));
        wb.undo().unwrap();
        wb.undo().unwrap();
        assert_eq!(wb.input(0, 1, 1).unwrap(), "");
        assert!(!wb.has_checkbox_format(0, 1, 1));
    }

    #[test]
    fn toggling_a_selection_sets_one_value_in_one_step() {
        let mut wb = Workbook::new().unwrap();
        wb.insert_checkboxes(0, &[r(1, 1, 3, 1)]).unwrap();
        wb.toggle_checkboxes(0, &[r(2, 1, 2, 1)]).unwrap();
        assert_eq!(boxed(&wb, 2, 1), Some(true));
        wb.toggle_checkboxes(0, &[r(1, 1, 4, 2)]).unwrap();
        assert_eq!([1, 2, 3].map(|row| boxed(&wb, row, 1)), [Some(true); 3]);
        wb.undo().unwrap();
        assert_eq!([1, 2, 3].map(|row| boxed(&wb, row, 1)), [Some(false), Some(true), Some(false)]);
        wb.redo().unwrap();
        wb.toggle_checkboxes(0, &[r(1, 1, 3, 1)]).unwrap();
        assert_eq!([1, 2, 3].map(|row| boxed(&wb, row, 1)), [Some(false); 3]);
    }

    #[test]
    fn delete_unchecks_then_removes() {
        let mut wb = Workbook::new().unwrap();
        wb.insert_checkboxes(0, &[r(1, 1, 2, 1)]).unwrap();
        wb.toggle_checkboxes(0, &[r(1, 1, 1, 1)]).unwrap();
        wb.set_input(0, 3, 1, "x").unwrap();
        wb.clear_ranges(0, &[r(1, 1, 1, 1), r(2, 1, 3, 1)], ClearWhat::Contents).unwrap();
        assert_eq!([boxed(&wb, 1, 1), boxed(&wb, 2, 1)], [Some(false); 2]);
        assert_eq!(wb.input(0, 3, 1).unwrap(), "");
        wb.clear_contents(0, r(1, 1, 3, 1)).unwrap();
        assert_eq!(wb.input(0, 1, 1).unwrap(), "");
        assert!(!wb.has_checkbox_format(0, 1, 1));
        wb.undo().unwrap();
        assert_eq!(boxed(&wb, 1, 1), Some(false));
    }

    #[test]
    fn locked_cells_of_a_protected_sheet_do_not_toggle() {
        let mut wb = Workbook::new().unwrap();
        wb.insert_checkboxes(0, &[r(1, 1, 2, 1)]).unwrap();
        wb.set_locked(0, r(2, 1, 2, 1), false).unwrap();
        wb.protect_sheet(0, None, Default::default()).unwrap();
        assert!(wb.toggle_checkboxes(0, &[r(1, 1, 1, 1)]).is_err());
        wb.toggle_checkboxes(0, &[r(1, 1, 2, 1)]).unwrap();
        assert_eq!([boxed(&wb, 1, 1), boxed(&wb, 2, 1)], [Some(false), Some(true)]);
    }

    #[test]
    fn copy_fill_paint_sort_and_row_insertion_keep_the_box() {
        let mut wb = Workbook::new().unwrap();
        wb.insert_checkboxes(0, &[r(1, 1, 2, 1)]).unwrap();
        wb.toggle_checkboxes(0, &[r(1, 1, 1, 1)]).unwrap();
        let text = wb.copy(0, r(1, 1, 1, 1), false).unwrap();
        wb.paste(0, 1, 3, &text).unwrap();
        assert_eq!(boxed(&wb, 1, 3), Some(true));
        wb.auto_fill(0, r(1, 3, 1, 3), r(1, 3, 3, 3)).unwrap();
        assert_eq!(boxed(&wb, 3, 3), Some(true));
        wb.set_input(0, 1, 5, "FALSE").unwrap();
        wb.paint_format(0, r(1, 1, 1, 1), 0, r(1, 5, 1, 5)).unwrap();
        assert_eq!(boxed(&wb, 1, 5), Some(false));
        let key = SortKey { col: 1, descending: false, color: None, list: None };
        wb.sort_range(0, r(1, 1, 2, 1), &[key], false).unwrap();
        assert_eq!([boxed(&wb, 1, 1), boxed(&wb, 2, 1)], [Some(false), Some(true)]);
        wb.insert_rows(0, 1, 1).unwrap();
        assert_eq!(boxed(&wb, 3, 1), Some(true));
    }

    #[test]
    fn saving_keeps_the_box_in_excels_form() {
        let mut wb = Workbook::new().unwrap();
        wb.insert_checkboxes(0, &[r(1, 1, 2, 1)]).unwrap();
        wb.toggle_checkboxes(0, &[r(1, 1, 1, 1)]).unwrap();
        wb.set_style(0, r(2, 1, 2, 1), "font.b", "true").unwrap();
        let bytes = wb.xlsx_bytes().unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
        for (part, has) in [
            ("xl/featurePropertyBag/featurePropertyBag.xml", "<bag type=\"Checkbox\"/>"),
            ("xl/styles.xml", "<xfpb:xfComplement i=\"0\"/>"),
            ("[Content_Types].xml", "application/vnd.ms-excel.featurepropertybag+xml"),
            ("xl/_rels/workbook.xml.rels", "relationships/FeaturePropertyBag"),
        ] {
            let xml = crate::ooxml::read_part(&mut zip, part).unwrap();
            assert!(xml.contains(has), "{part}: {xml}");
        }
        let path = std::env::temp_dir().join(format!("cellx-checkbox-{}.xlsx", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        let back = Workbook::open_xlsx(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!([boxed(&back, 1, 1), boxed(&back, 2, 1)], [Some(true), Some(false)]);
    }
}
