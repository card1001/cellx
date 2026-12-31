//! CellX: one part of a cell's style without a copy of all of it.
//!
//! `get_style_for_cell` clones the font, the fill, the borders and the number
//! format. Reading a screenful or filtering a column needs one of them for
//! each cell, and the copy was most of the time.

use crate::{
    model::Model,
    number_format::num_fmt_code,
    types::{Border, CellXfs, Font},
};

impl Model<'_> {
    fn cell_xf(&self, sheet: u32, row: i32, column: i32) -> Result<&CellXfs, String> {
        let index = self.get_cell_style_index(sheet, row, column)?;
        self.workbook
            .styles
            .cell_xfs
            .get(index as usize)
            .ok_or_else(|| "Invalid index provided".to_string())
    }

    /// The number format of a cell, as in `get_style_for_cell(…).num_fmt`.
    pub fn num_fmt_of_cell(&self, sheet: u32, row: i32, column: i32) -> Result<&str, String> {
        let xf = self.cell_xf(sheet, row, column)?;
        Ok(num_fmt_code(xf.num_fmt_id, &self.workbook.styles.num_fmts))
    }

    pub(crate) fn font_of_cell(&self, sheet: u32, row: i32, column: i32) -> Result<&Font, String> {
        let xf = self.cell_xf(sheet, row, column)?;
        self.workbook
            .styles
            .fonts
            .get(xf.font_id as usize)
            .ok_or_else(|| "Invalid font".to_string())
    }

    pub(crate) fn border_of_cell(
        &self,
        sheet: u32,
        row: i32,
        column: i32,
    ) -> Result<&Border, String> {
        let xf = self.cell_xf(sheet, row, column)?;
        self.workbook
            .styles
            .borders
            .get(xf.border_id as usize)
            .ok_or_else(|| "Invalid border".to_string())
    }
}
