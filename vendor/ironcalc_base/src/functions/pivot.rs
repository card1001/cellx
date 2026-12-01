//! CellX: GETPIVOTDATA. The engine does not know pivot tables; the application
//! tells it where each one is and what every row and column of its output
//! stands for (`Model::pivot_tables`). GETPIVOTDATA finds the row and the
//! column whose items are exactly the ones asked for and reads that cell, so
//! it returns the value the table shows (subtotals and grand totals
//! included), as it now is.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::{
    calc_result::CalcResult,
    expressions::{parser::Node, token::Error, types::CellReferenceIndex},
    model::Model,
    number_format::excel_number_to_text,
};

/// One row (or column) of a pivot table's output.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PivotLine {
    /// Rows (columns) from the table's first cell.
    pub offset: i32,
    /// The field items it stands for: none for a grand total, some of the
    /// fields for a subtotal, all of them for a line of items.
    pub items: Vec<(String, String)>,
    /// The value (index into `PivotLayout::data_fields`) when the line holds
    /// only one of several.
    pub data: Option<usize>,
}

/// What a pivot table's output holds, relative to its first cell.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PivotLayout {
    /// The names a value can be asked by, per value: its caption ("Sum of
    /// Score", "합계 : 점수") and its field ("Score").
    pub data_fields: Vec<Vec<String>>,
    pub row_fields: Vec<String>,
    pub column_fields: Vec<String>,
    pub rows: Vec<PivotLine>,
    pub columns: Vec<PivotLine>,
}

/// A pivot table on a sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct PivotTableLookup {
    pub sheet: u32,
    pub row: i32,
    pub column: i32,
    pub height: i32,
    pub width: i32,
    pub layout: Arc<PivotLayout>,
}

impl PivotTableLookup {
    fn contains(&self, sheet: u32, row: i32, column: i32) -> bool {
        sheet == self.sheet
            && (self.row..self.row + self.height).contains(&row)
            && (self.column..self.column + self.width).contains(&column)
    }

    /// The same table at the same place, without comparing the layouts' contents.
    pub fn same(&self, other: &PivotTableLookup) -> bool {
        (self.sheet, self.row, self.column, self.height, self.width)
            == (other.sheet, other.row, other.column, other.height, other.width)
            && Arc::ptr_eq(&self.layout, &other.layout)
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// An item asked for: text compares without case, a number (a date) by value.
enum Wanted {
    Text(String),
    Number(f64),
}

impl Wanted {
    fn matches(&self, item: &str) -> bool {
        match self {
            Wanted::Number(n) => match item.trim().parse::<f64>() {
                Ok(v) => (v - n).abs() <= 1e-9 * n.abs().max(1.0),
                Err(_) => same_name(item, &excel_number_to_text(*n)),
            },
            Wanted::Text(t) => same_name(item, t),
        }
    }
}

/// The line whose items are exactly the ones asked for (the last of several:
/// a group's label line comes before its subtotal line when subtotals are at
/// the bottom).
fn find_line<'a>(lines: &'a [PivotLine], wanted: &[(&String, &Wanted)], data: usize) -> Option<&'a PivotLine> {
    lines
        .iter()
        .filter(|l| l.data.is_none_or(|d| d == data))
        .filter(|l| {
            l.items.len() == wanted.len()
                && wanted
                    .iter()
                    .all(|(field, item)| l.items.iter().any(|(f, i)| same_name(f, field) && item.matches(i)))
        })
        .last()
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
            Ok(s) => s,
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
        let tables = self.pivot_tables.clone();
        let Some(table) = tables.iter().find(|t| t.contains(at.sheet, at.row, at.column)) else {
            return not_found("Not a reference to a pivot table");
        };
        let layout = &table.layout;
        let Some(data) = layout
            .data_fields
            .iter()
            .position(|names| names.iter().any(|n| same_name(n, &data_name)))
        else {
            return not_found("The pivot table has no such value");
        };
        let mut pairs: Vec<(String, Wanted)> = Vec::new();
        for pair in args[2..].chunks(2) {
            let field = match self.get_string(&pair[0], cell) {
                Ok(s) => s,
                Err(e) => return e,
            };
            let item = match self.evaluate_node_in_context(&pair[1], cell) {
                CalcResult::Number(n) => Wanted::Number(n),
                CalcResult::Boolean(b) => Wanted::Text(if b { "TRUE" } else { "FALSE" }.to_string()),
                e @ CalcResult::Error { .. } => return e,
                other => match self.cast_to_string(other, cell) {
                    Ok(s) => Wanted::Text(s),
                    Err(e) => return e,
                },
            };
            if pairs.iter().any(|(f, _)| same_name(f, &field)) {
                return not_found("A field is asked for twice");
            }
            pairs.push((field, item));
        }
        let mut on_rows = Vec::new();
        let mut on_columns = Vec::new();
        for (field, item) in &pairs {
            if layout.row_fields.iter().any(|f| same_name(f, field)) {
                on_rows.push((field, item));
            } else if layout.column_fields.iter().any(|f| same_name(f, field)) {
                on_columns.push((field, item));
            } else {
                return not_found("The pivot table has no such field");
            }
        }
        let (Some(r), Some(c)) = (
            find_line(&layout.rows, &on_rows, data),
            find_line(&layout.columns, &on_columns, data),
        ) else {
            return not_found("The pivot table shows no such item");
        };
        let target = CellReferenceIndex {
            sheet: table.sheet,
            row: table.row + r.offset,
            column: table.column + c.offset,
        };
        match self.evaluate_cell(target) {
            CalcResult::EmptyCell | CalcResult::EmptyArg => not_found("The pivot table shows no value there"),
            v => v,
        }
    }
}
