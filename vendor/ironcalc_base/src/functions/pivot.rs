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
    formatter::dates::from_excel_date,
    number_format::excel_number_to_text,
};
use chrono::Datelike;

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
    /// Fields whose items are date groups (years, quarters, months), so a
    /// date or a group number finds its group.
    #[serde(default)]
    pub date_groups: Vec<PivotDateGroup>,
}

/// How a field's dates are grouped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PivotGroupBy {
    /// "2024"
    Years,
    /// The four quarters ("Qtr1", or Excel's item 1 to 4).
    Quarters,
    /// The twelve months ("Jan", "1월", CellX's "01").
    Months,
    /// CellX's "2024-Q1".
    YearQuarters,
    /// CellX's "2024-03".
    YearMonths,
    /// Days of the year ("5-Jan", Excel's items 1 to 366), or with an
    /// interval of more than one day, runs of days from the start date.
    Days,
    /// The 24 hours ("1 AM").
    Hours,
    /// The 60 minutes (":05").
    Minutes,
    /// The 60 seconds (":05").
    Seconds,
    /// Numbers in equal steps from a start ("10-19", `groupBy="range"`).
    Range,
}

/// The start, end and step of a grouping (`rangePr` `startNum`/`startDate`,
/// `endNum`/`endDate`, `groupInterval`), for numbers in steps and runs of
/// days.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PivotRange {
    pub start: f64,
    pub end: f64,
    pub interval: f64,
}

/// A field grouped by dates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PivotDateGroup {
    pub field: String,
    pub by: PivotGroupBy,
    /// Excel's group items in order: "<start", the groups, ">end". A quarter
    /// or month is found by its place there (the labels depend on the
    /// language Excel ran in). Empty when the labels say it (CellX's).
    #[serde(default)]
    pub items: Vec<String>,
    /// Where the steps start and how long they are (numbers grouped in
    /// steps, days grouped in runs).
    #[serde(default)]
    pub range: Option<PivotRange>,
}

impl PivotDateGroup {
    /// Whether the group shown as `item` holds `n`: a group number (month 1
    /// to 12, quarter 1 to 4, a year, hour 0 to 23, minute or second 0 to
    /// 59) or a date, time or number in it.
    fn holds(&self, item: &str, n: f64) -> bool {
        let item = item.trim();
        let place = || -> Option<u32> {
            if self.items.is_empty() {
                item.parse().ok()
            } else {
                self.items.iter().position(|i| i.trim() == item).map(|p| p as u32)
            }
        };
        let whole = n.fract() == 0.0;
        let small = |max: f64| whole && (1.0..=max).contains(&n);
        let date = || from_excel_date(n.floor() as i64).ok();
        // Seconds since midnight, rounded to the second.
        let clock = || ((n - n.floor()) * 86400.0).round() as u32 % 86400;
        // A time part: a whole number up to `max` is the part itself.
        let part = |max: f64, of: fn(u32) -> u32| {
            let Some(k) = place().filter(|k| (1..=max as u32 + 1).contains(k)) else { return false };
            let want = if whole && (0.0..=max).contains(&n) { n as u32 } else { of(clock()) };
            want + 1 == k
        };
        match self.by {
            PivotGroupBy::Years => {
                let Ok(year) = item.parse::<i32>() else { return false };
                if whole && (1900.0..=9999.0).contains(&n) && n as i32 == year {
                    return true;
                }
                date().is_some_and(|d| d.year() == year)
            }
            PivotGroupBy::Months | PivotGroupBy::Quarters => {
                let months = self.by == PivotGroupBy::Months;
                let max = if months { 12.0 } else { 4.0 };
                let of = |d: chrono::NaiveDate| if months { d.month() } else { d.month0() / 3 + 1 };
                let Some(k) = place().filter(|k| (1..=max as u32).contains(k)) else { return false };
                if small(max) {
                    return n as u32 == k;
                }
                date().is_some_and(|d| of(d) == k)
            }
            PivotGroupBy::YearQuarters => {
                date().is_some_and(|d| item.eq_ignore_ascii_case(&format!("{}-Q{}", d.year(), d.month0() / 3 + 1)))
            }
            PivotGroupBy::YearMonths => date().is_some_and(|d| item == format!("{}-{:02}", d.year(), d.month())),
            PivotGroupBy::Days if self.range.is_none_or(|r| r.interval <= 1.0) => {
                // Excel's day items follow a leap year: 1 is Jan 1, 60 is Feb 29.
                let Some(day) = place().and_then(|k| chrono::NaiveDate::from_yo_opt(2000, k)) else { return false };
                date().is_some_and(|d| (d.month(), d.day()) == (day.month(), day.day()))
            }
            PivotGroupBy::Days | PivotGroupBy::Range => {
                let Some(r) = self.range.filter(|r| r.interval > 0.0) else { return false };
                let Some(k) = place() else { return false };
                let x = if self.by == PivotGroupBy::Days { n.floor() } else { n };
                // The items are "<start", the steps, ">end".
                if k == 0 {
                    return x < r.start;
                }
                if !self.items.is_empty() && k as usize == self.items.len() - 1 {
                    return x > r.end;
                }
                if x < r.start || x > r.end {
                    return false;
                }
                // A little room so that 0.3 in steps of 0.1 lands in its step.
                let step = ((x - r.start) / r.interval + 1e-9).floor();
                step as u32 + 1 == k
            }
            PivotGroupBy::Hours => part(23.0, |s| s / 3600),
            PivotGroupBy::Minutes => part(59.0, |s| s / 60 % 60),
            PivotGroupBy::Seconds => part(59.0, |s| s % 60),
        }
    }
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
    fn matches(&self, item: &str, group: Option<&PivotDateGroup>) -> bool {
        match self {
            Wanted::Number(n) => match group {
                Some(g) => g.holds(item, *n),
                None => match item.trim().parse::<f64>() {
                    Ok(v) => (v - n).abs() <= 1e-9 * n.abs().max(1.0),
                    Err(_) => same_name(item, &excel_number_to_text(*n)),
                },
            },
            Wanted::Text(t) => same_name(item, t),
        }
    }
}

/// The line whose items are exactly the ones asked for (the last of several:
/// a group's label line comes before its subtotal line when subtotals are at
/// the bottom).
fn find_line<'a>(
    lines: &'a [PivotLine],
    wanted: &[(&String, &Wanted)],
    data: usize,
    groups: &[PivotDateGroup],
) -> Option<&'a PivotLine> {
    let group_of = |field: &str| groups.iter().find(|g| same_name(&g.field, field));
    lines
        .iter()
        .filter(|l| l.data.is_none_or(|d| d == data))
        .filter(|l| {
            l.items.len() == wanted.len()
                && wanted
                    .iter()
                    .all(|(field, item)| l.items.iter().any(|(f, i)| same_name(f, field) && item.matches(i, group_of(field))))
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
            find_line(&layout.rows, &on_rows, data, &layout.date_groups),
            find_line(&layout.columns, &on_columns, data, &layout.date_groups),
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
