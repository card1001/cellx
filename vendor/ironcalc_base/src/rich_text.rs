//! CellX: text whose parts have their own fonts. A cell points at its shared
//! string, and `Workbook::rich_strings` holds the runs of the strings that have
//! them, so every way of copying a [`Cell`] keeps them. Where a cell is written
//! again from its text (filling, pasting, moving rows and columns), the string
//! is set again afterwards.

use crate::{
    model::Model,
    types::{Cell, TextRun},
    user_model::history::Diff,
    UserModel,
};

impl Model<'_> {
    fn string_index(&self, sheet: u32, row: i32, column: i32) -> Option<i32> {
        let worksheet = self.workbook.worksheet(sheet).ok()?;
        match *worksheet.cell(row, column)? {
            Cell::SharedString { si, .. } => Some(si),
            _ => None,
        }
    }

    /// The shared string of a cell whose text has fonts of its own.
    pub fn rich_index(&self, sheet: u32, row: i32, column: i32) -> Option<i32> {
        if self.workbook.rich_strings.is_empty() {
            return None;
        }
        self.string_index(sheet, row, column)
            .filter(|si| self.workbook.rich_strings.contains_key(si))
    }

    /// The runs of a cell whose text has fonts of its own.
    pub fn rich_text(&self, sheet: u32, row: i32, column: i32) -> Option<&[TextRun]> {
        let si = self.rich_index(sheet, row, column)?;
        self.workbook.rich_strings.get(&si).map(Vec::as_slice)
    }

    /// Points a text cell at another shared string of the same text. Returns
    /// the one it had, or `None` if the cell does not hold that text.
    pub(crate) fn set_string_index(
        &mut self,
        sheet: u32,
        row: i32,
        column: i32,
        si: i32,
    ) -> Option<i32> {
        let old = self.string_index(sheet, row, column)?;
        let strings = &self.workbook.shared_strings;
        if old == si || strings.get(old as usize)? != strings.get(si as usize)? {
            return None;
        }
        let style = self.workbook.worksheet(sheet).ok()?.get_style(row, column);
        self.workbook
            .worksheet_mut(sheet)
            .ok()?
            .set_cell_with_string(row, column, si, style)
            .ok()?;
        Some(old)
    }

    /// Adds a string with runs; it is not found when a plain text is typed.
    fn add_rich_string(&mut self, runs: Vec<TextRun>) -> i32 {
        let si = self.workbook.shared_strings.len() as i32;
        let text = runs.iter().map(|r| r.text.as_str()).collect();
        self.workbook.shared_strings.push(text);
        self.workbook.rich_strings.insert(si, runs);
        si
    }
}

impl UserModel<'_> {
    /// Gives a cell the runs of the string `si` again after its text was
    /// written, as part of the caller's step.
    pub(crate) fn keep_rich_diff(
        &mut self,
        sheet: u32,
        row: i32,
        column: i32,
        si: Option<i32>,
        diff_list: &mut Vec<Diff>,
    ) {
        let Some(new_value) = si else { return };
        if let Some(old_value) = self.model.set_string_index(sheet, row, column, new_value) {
            diff_list.push(Diff::SetStringIndex {
                sheet,
                row,
                column,
                old_value,
                new_value,
            });
        }
    }

    /// Gives a cell the runs of the string `si` (see [`Model::rich_index`]) if
    /// it holds the same text.
    pub fn keep_rich_text(&mut self, sheet: u32, row: i32, column: i32, si: i32) {
        let mut diff_list = Vec::new();
        self.keep_rich_diff(sheet, row, column, Some(si), &mut diff_list);
        if !diff_list.is_empty() {
            self.push_diff_list(diff_list);
        }
    }

    /// Sets the fonts of the parts of a cell's text, or takes them away (no
    /// runs with a font). Fails if the runs are not the cell's text.
    pub fn set_rich_text(
        &mut self,
        sheet: u32,
        row: i32,
        column: i32,
        runs: Vec<TextRun>,
    ) -> Result<(), String> {
        let text: String = runs.iter().map(|r| r.text.as_str()).collect();
        let current = self
            .model
            .string_index(sheet, row, column)
            .and_then(|si| self.model.workbook.shared_strings.get(si as usize));
        if current != Some(&text) {
            return Err("The runs are not the text of the cell".to_string());
        }
        let si = if runs.iter().any(|r| r.font.is_some()) {
            self.model.add_rich_string(runs)
        } else {
            self.model.plain_string_index(&text)
        };
        self.keep_rich_text(sheet, row, column, si);
        Ok(())
    }
}
