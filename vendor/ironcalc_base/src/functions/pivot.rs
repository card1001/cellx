//! CellX: GETPIVOTDATA. The engine does not know pivot tables; the application
//! tells it where each table's items and values are (`Model::pivot_lookups`),
//! and GETPIVOTDATA reads the table's cells from there, so a refreshed table
//! is read as it now is.

use crate::{
    calc_result::CalcResult,
    expressions::{parser::Node, token::Error, types::CellReferenceIndex},
    model::Model,
};

/// Where a pivot table's items and values are on its sheet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PivotLookup {
    pub sheet: u32,
    /// The whole table: a reference anywhere in it names the table.
    pub r0: i32,
    pub c0: i32,
    pub r1: i32,
    pub c1: i32,
    /// The names a value can be asked by, per value: its caption ("Sum of
    /// Score", "합계 : 점수") and its field ("Score").
    pub data_fields: Vec<Vec<String>>,
    /// The row fields and the column holding each one's items.
    pub row_fields: Vec<(String, i32)>,
    /// The rows of items (first, last).
    pub item_rows: (i32, i32),
    /// The grand total row.
    pub total_row: Option<i32>,
    /// The column field and the row holding its items.
    pub column_field: Option<(String, i32)>,
    pub columns: Vec<PivotColumn>,
}

/// A column of values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PivotColumn {
    pub col: i32,
    /// The value (index into `data_fields`) the column holds.
    pub data: usize,
    /// The column's values are for every item of the column field (a grand
    /// total column, or every column of a table without a column field).
    pub total: bool,
    /// Text after the item in the column's heading (" - 합계 : 금액" when
    /// a table shows several values for each item).
    pub suffix: String,
}

fn text_of(v: &CalcResult) -> Option<String> {
    match v {
        CalcResult::String(s) => Some(s.trim().to_lowercase()),
        CalcResult::Number(n) => Some(format!("{n}")),
        CalcResult::Boolean(b) => Some(if *b { "true" } else { "false" }.to_string()),
        CalcResult::EmptyCell | CalcResult::EmptyArg => Some(String::new()),
        _ => None,
    }
}

/// An item asked for against the label in a cell: numbers as numbers (a date
/// item and a date label), everything else as text, ignoring case.
fn same_item(item: &CalcResult, label: &CalcResult) -> bool {
    match (item, label) {
        (CalcResult::Number(a), CalcResult::Number(b)) => (a - b).abs() < 1e-9,
        _ => match (text_of(item), text_of(label)) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        },
    }
}

impl Model<'_> {
    /// GETPIVOTDATA(data_field, pivot_table, [field1, item1], ...)
    pub(crate) fn fn_getpivotdata(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() < 2 || args.len() > 254 {
            return CalcResult::new_args_number_error(cell);
        }
        let not_found = |message: &str| CalcResult::new_error(Error::REF, cell, message.to_string());
        if args.len() % 2 != 0 {
            return not_found("Fields and items come in pairs");
        }
        let data_name = match self.get_string(&args[0], cell) {
            Ok(s) => s.trim().to_lowercase(),
            Err(e) => return e,
        };
        let mut table_arg = &args[1];
        if let Node::ImplicitIntersection { child, .. } = table_arg {
            table_arg = child;
        }
        let at = match self.get_reference(table_arg, cell) {
            Ok(r) => r.left,
            Err(e) => return e,
        };
        let Some(pivot) = self
            .pivot_lookups
            .iter()
            .find(|p| p.sheet == at.sheet && (p.r0..=p.r1).contains(&at.row) && (p.c0..=p.c1).contains(&at.column))
            .cloned()
        else {
            return not_found("Not a reference to a pivot table");
        };
        let Some(data) = pivot
            .data_fields
            .iter()
            .position(|names| names.iter().any(|n| n.trim().to_lowercase() == data_name))
        else {
            return not_found("The pivot table has no such value");
        };
        // The fields asked for: row fields by their column, the column field.
        let mut rows: Vec<(i32, CalcResult)> = Vec::new();
        let mut column_item: Option<CalcResult> = None;
        for pair in args[2..].chunks(2) {
            let field = match self.get_string(&pair[0], cell) {
                Ok(s) => s.trim().to_lowercase(),
                Err(e) => return e,
            };
            let item = self.evaluate_node_in_context(&pair[1], cell);
            if item.is_error() {
                return item;
            }
            if let Some((_, col)) = pivot.row_fields.iter().find(|(name, _)| name.trim().to_lowercase() == field) {
                if rows.iter().any(|(c, _)| c == col) {
                    return not_found("A field is asked for twice");
                }
                rows.push((*col, item));
            } else if pivot.column_field.as_ref().is_some_and(|(name, _)| name.trim().to_lowercase() == field) {
                if column_item.is_some() {
                    return not_found("A field is asked for twice");
                }
                column_item = Some(item);
            } else {
                return not_found("The pivot table has no such field");
            }
        }
        // A row: the grand total row when no row field is asked for, else the
        // row of items with every row field (the tables show no subtotals).
        let row = if rows.is_empty() {
            match pivot.total_row {
                Some(r) => r,
                None => return not_found("The pivot table shows no grand total"),
            }
        } else {
            if rows.len() != pivot.row_fields.len() && pivot.row_fields.len() > 1 {
                return not_found("The pivot table shows no subtotals");
            }
            let mut found = None;
            for r in pivot.item_rows.0..=pivot.item_rows.1 {
                let mut all = true;
                for (col, item) in &rows {
                    let label = self.evaluate_cell(CellReferenceIndex { sheet: pivot.sheet, row: r, column: *col });
                    if !same_item(item, &label) {
                        all = false;
                        break;
                    }
                }
                if all {
                    found = Some(r);
                    break;
                }
            }
            match found {
                Some(r) => r,
                None => return not_found("The pivot table has no such item"),
            }
        };
        let mut col = None;
        for c in pivot.columns.iter().filter(|c| c.data == data) {
            match (&column_item, c.total) {
                (None, true) => col = Some(c.col),
                (Some(item), false) => {
                    let (_, header_row) = pivot.column_field.clone().unwrap_or_default();
                    let mut label = self.evaluate_cell(CellReferenceIndex { sheet: pivot.sheet, row: header_row, column: c.col });
                    if !c.suffix.is_empty() {
                        if let CalcResult::String(s) = &label {
                            let lower = s.to_lowercase();
                            let suffix = c.suffix.to_lowercase();
                            if let Some(stripped) = lower.strip_suffix(&suffix) {
                                label = CalcResult::String(stripped.to_string());
                            }
                        }
                    }
                    if same_item(item, &label) {
                        col = Some(c.col);
                    }
                }
                _ => continue,
            }
            if col.is_some() {
                break;
            }
        }
        let Some(col) = col else {
            return not_found("The pivot table has no such item");
        };
        match self.evaluate_cell(CellReferenceIndex { sheet: pivot.sheet, row, column: col }) {
            CalcResult::EmptyCell => not_found("The pivot table shows no value there"),
            v => v,
        }
    }
}
