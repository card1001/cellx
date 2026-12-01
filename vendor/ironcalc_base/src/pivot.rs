//! CellX: GETPIVOTDATA.
//!
//! The engine knows nothing about pivot tables: the application tells it where
//! each one is and what every row and column of its output stands for
//! (`Model::set_pivot_tables`). GETPIVOTDATA finds the row and the column whose
//! items are exactly the ones asked for and returns that cell, so it reads the
//! value the pivot shows (subtotals and grand totals included), whatever its layout.

use std::sync::Arc;

use crate::{
    calc_result::CalcResult,
    expressions::{parser::Node, token::Error, types::CellReferenceIndex},
    model::Model,
    number_format::excel_number_to_text,
};

/// One row (or column) of a pivot's output.
#[derive(Clone, Debug, PartialEq)]
pub struct PivotLine {
    /// Rows (columns) from the pivot's top left cell.
    pub offset: i32,
    /// The field items it stands for: none for a grand total, some of the
    /// fields for a subtotal, all of them for a detail line.
    pub items: Vec<(String, String)>,
    /// The value field (index into `PivotLayout::data_fields`) when it holds
    /// only one of several.
    pub data: Option<usize>,
}

/// What a pivot's output holds, relative to its top left cell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PivotLayout {
    /// For each value field, the names GETPIVOTDATA accepts ("Sum of Sales", "Sales").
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
            && row >= self.row
            && row < self.row + self.height
            && column >= self.column
            && column < self.column + self.width
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// An item asked for: text compares without case, a number by value.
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

/// The line whose items are exactly the asked ones (the last of several: a
/// group's label line comes before its subtotal line when subtotals are at the bottom).
fn find_line<'a>(
    lines: &'a [PivotLine],
    wanted: &[(&String, &Wanted)],
    data: usize,
) -> Option<&'a PivotLine> {
    lines
        .iter()
        .filter(|l| l.data.is_none_or(|d| d == data))
        .filter(|l| {
            l.items.len() == wanted.len()
                && wanted.iter().all(|(field, item)| {
                    l.items
                        .iter()
                        .any(|(f, i)| same_name(f, field) && item.matches(i))
                })
        })
        .last()
}

impl Model<'_> {
    /// Tells the engine where the pivot tables are (GETPIVOTDATA).
    pub fn set_pivot_tables(&mut self, tables: Vec<PivotTableLookup>) {
        self.pivot_tables = Arc::new(tables);
    }

    /// GETPIVOTDATA(data_field, pivot_table, [field1, item1], ...)
    pub(crate) fn fn_getpivotdata(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() < 2 || args.len() % 2 != 0 {
            return CalcResult::new_args_number_error(cell);
        }
        let not_found = |m: &str| CalcResult::new_error(Error::REF, cell, m.to_string());
        let data_field = match self.get_string(&args[0], cell) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let at = match self.evaluate_node_with_reference(&args[1], cell) {
            CalcResult::Range { left, .. } => left,
            e @ CalcResult::Error { .. } => return e,
            _ => return not_found("Not a reference"),
        };
        let tables = self.pivot_tables.clone();
        let Some(table) = tables.iter().find(|t| t.contains(at.sheet, at.row, at.column)) else {
            return not_found("Not in a pivot table");
        };
        let layout = &table.layout;
        let Some(data) = layout
            .data_fields
            .iter()
            .position(|names| names.iter().any(|n| same_name(n, &data_field)))
        else {
            return not_found("No such value field");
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
                return not_found("No such field");
            }
        }
        let (Some(r), Some(c)) = (
            find_line(&layout.rows, &on_rows, data),
            find_line(&layout.columns, &on_columns, data),
        ) else {
            return not_found("No such item");
        };
        let target = CellReferenceIndex {
            sheet: table.sheet,
            row: table.row + r.offset,
            column: table.column + c.offset,
        };
        match self.evaluate_cell(target) {
            CalcResult::EmptyCell | CalcResult::EmptyArg => not_found("Empty pivot cell"),
            v => v,
        }
    }
}
