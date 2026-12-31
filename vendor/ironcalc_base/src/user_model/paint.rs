//! Raw style and conditional formatting writes for the format painter. Each
//! call is one step of the undo history.

use crate::cf_types::CfRule;
use crate::types::Style;
use crate::user_model::history::Diff;
use crate::UserModel;

impl UserModel<'_> {
    /// Sets (`Some`) or removes (`None`) whole column and row styles, then sets
    /// the style of single cells.
    pub fn paint_styles(
        &mut self,
        sheet: u32,
        columns: &[(i32, Option<Style>)],
        rows: &[(i32, Option<Style>)],
        cells: &[(i32, i32, Style)],
    ) -> Result<(), String> {
        let mut diff_list = Vec::new();
        for (column, style) in columns {
            let (column, old_value) = (*column, self.model.get_column_style(sheet, *column)?);
            match style {
                Some(style) => {
                    self.model.set_column_style(sheet, column, style)?;
                    diff_list.push(Diff::SetColumnStyle {
                        sheet,
                        column,
                        old_value: Box::new(old_value),
                        new_value: Box::new(style.clone()),
                    });
                }
                None if old_value.is_some() => {
                    self.model.delete_column_style(sheet, column)?;
                    diff_list.push(Diff::DeleteColumnStyle {
                        sheet,
                        column,
                        old_value: Box::new(old_value),
                    });
                }
                None => {}
            }
        }
        for (row, style) in rows {
            let (row, old_value) = (*row, self.model.get_row_style(sheet, *row)?);
            match style {
                Some(style) => {
                    self.model.set_row_style(sheet, row, style)?;
                    diff_list.push(Diff::SetRowStyle {
                        sheet,
                        row,
                        old_value: Box::new(old_value),
                        new_value: Box::new(style.clone()),
                    });
                }
                None if old_value.is_some() => {
                    self.model.delete_row_style(sheet, row)?;
                    diff_list.push(Diff::DeleteRowStyle {
                        sheet,
                        row,
                        old_value: Box::new(old_value),
                    });
                }
                None => {}
            }
        }
        // Cells last: a row or column style also restyles the cells it covers.
        for (row, column, style) in cells {
            let (row, column) = (*row, *column);
            let old_value = self.model.get_cell_style_or_none(sheet, row, column)?;
            self.model.set_cell_style(sheet, row, column, style)?;
            diff_list.push(Diff::SetCellStyle {
                sheet,
                row,
                column,
                old_value: std::sync::Arc::new(old_value),
                new_value: std::sync::Arc::new(style.clone()),
            });
        }
        self.push_diff_list(diff_list);
        Ok(())
    }

    /// Replaces the range and the stored rule of the conditional formatting
    /// entry at `index`, keeping its `dxf_id` and priority.
    pub fn set_conditional_formatting_stored(
        &mut self,
        sheet: u32,
        index: u32,
        range: &str,
        rule: CfRule,
    ) -> Result<(), String> {
        let entry = self
            .model
            .workbook
            .worksheet_mut(sheet)?
            .conditional_formatting
            .get_mut(index as usize)
            .ok_or_else(|| format!("Conditional formatting index {index} out of bounds"))?;
        let old_range = std::mem::replace(&mut entry.range, range.to_string());
        let old_rule = std::mem::replace(&mut entry.cf_rule, rule.clone());
        let old_priority = entry.priority;
        self.push_diff_list(vec![Diff::UpdateConditionalFormatting {
            sheet,
            index,
            old_range,
            old_rule: Box::new(old_rule),
            old_priority,
            new_range: range.to_string(),
            new_rule: Box::new(rule),
        }]);
        self.evaluate_if_not_paused();
        Ok(())
    }

    /// Adds an already stored rule (from any sheet of this workbook) with the
    /// highest priority of `sheet`.
    pub fn add_conditional_formatting_stored(
        &mut self,
        sheet: u32,
        range: &str,
        rule: CfRule,
    ) -> Result<(), String> {
        let ws = self.model.workbook.worksheet_mut(sheet)?;
        let priority = ws
            .conditional_formatting
            .iter()
            .map(|cf| cf.priority)
            .max()
            .map_or(1, |p| p + 1);
        ws.conditional_formatting
            .push(crate::cf_types::ConditionalFormatting {
                range: range.to_string(),
                cf_rule: rule.clone(),
                priority,
            });
        self.push_diff_list(vec![Diff::AddConditionalFormatting {
            sheet,
            range: range.to_string(),
            rule: Box::new(rule),
            priority,
        }]);
        self.evaluate_if_not_paused();
        Ok(())
    }
}
