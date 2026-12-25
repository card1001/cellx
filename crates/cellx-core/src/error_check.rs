//! 오류 검사 (Excel's background error checking): the rules behind the green
//! triangle, their fixes, and the errors the user chose to ignore (xlsx
//! `ignoredErrors`).
//!
//! Cells are checked only where asked: the rows on screen, or one slice of a
//! sheet at a time, so that a sheet with millions of cells costs nothing until
//! someone looks. The rules do not parse whole columns: neighbours are compared
//! by their shared R1C1 formula, and a table column is judged by a sample.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::refs::{column_name, offset_refs, ref_spans, Axis, LAST_COL, LAST_ROW};
use crate::sheetopts::Guard;
use crate::value::Scalar;
use crate::workbook::{CellRange, RecalcStats, Workbook};

/// A rule; its name is the attribute of xlsx `ignoredError` that switches it off.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorRule {
    /// A formula that comes to an error value.
    #[serde(rename = "evalError")]
    EvalError,
    /// A column of a table whose cell differs from the column's formula.
    #[serde(rename = "calculatedColumn")]
    CalculatedColumn,
    /// A formula unlike the same formula on both sides of it.
    #[serde(rename = "formula")]
    Inconsistent,
    /// `SUM(A1:A3)` with numbers left between the range and the formula.
    #[serde(rename = "formulaRange")]
    OmitsCells,
    #[serde(rename = "numberStoredAsText")]
    NumberAsText,
    #[serde(rename = "twoDigitTextYear")]
    TwoDigitYear,
    #[serde(rename = "unlockedFormula")]
    Unlocked,
    /// Off unless asked for, as in Excel.
    #[serde(rename = "emptyCellReference")]
    EmptyReference,
}

impl ErrorRule {
    fn flag(self) -> &'static str {
        match self {
            ErrorRule::EvalError => "evalError",
            ErrorRule::CalculatedColumn => "calculatedColumn",
            ErrorRule::Inconsistent => "formula",
            ErrorRule::OmitsCells => "formulaRange",
            ErrorRule::NumberAsText => "numberStoredAsText",
            ErrorRule::TwoDigitYear => "twoDigitTextYear",
            ErrorRule::Unlocked => "unlockedFormula",
            ErrorRule::EmptyReference => "emptyCellReference",
        }
    }
}

/// Every attribute of `ignoredError`; the ones without a rule are kept as read.
const FLAGS: [&str; 9] = [
    "evalError",
    "twoDigitTextYear",
    "numberStoredAsText",
    "formula",
    "formulaRange",
    "unlockedFormula",
    "emptyCellReference",
    "listDataValidation",
    "calculatedColumn",
];

/// Cells whose errors of some rules are not shown.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct IgnoredError {
    pub sheet: u32,
    pub range: CellRange,
    pub flags: Vec<String>,
}

/// A cell with an error, under the first rule it breaks.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct CellError {
    pub row: i32,
    pub col: i32,
    pub rule: ErrorRule,
    /// What the fix would enter, for the rules that replace the formula.
    pub fix: Option<String>,
}

/// A slice of a sheet's errors, and where the next one starts.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ErrorScan {
    pub errors: Vec<CellError>,
    pub next_row: Option<i32>,
}

/// Rows of a table column looked at to find its formula.
const COLUMN_SAMPLE: i32 = 200;
/// Cells between a summed range and its formula that are looked at.
const MAX_GAP: i32 = 1000;

/// A table column's formula: its R1C1 text and a row holding it.
type ColumnFormula = Option<(String, i32)>;

struct Checker<'a> {
    wb: &'a Workbook,
    sheet: u32,
    rules: &'a [ErrorRule],
    ignored: Vec<&'a IgnoredError>,
    /// (first data row, last data row, first column, last column) per table.
    tables: Vec<(i32, i32, i32, i32)>,
    columns: HashMap<(i32, i32), ColumnFormula>,
}

impl<'a> Checker<'a> {
    fn new(wb: &'a Workbook, sheet: u32, rules: &'a [ErrorRule]) -> Self {
        let tables = match rules.contains(&ErrorRule::CalculatedColumn) {
            true => wb
                .tables_on(sheet)
                .into_iter()
                .map(|t| (t.range.r0 + t.header as i32, t.range.r1 - t.totals as i32, t.range.c0, t.range.c1))
                .collect(),
            false => Vec::new(),
        };
        let ignored = wb.ignored_errors.iter().filter(|i| i.sheet == sheet).collect();
        Checker { wb, sheet, rules, ignored, tables, columns: HashMap::new() }
    }

    /// The R1C1 text of a cell's formula; equal for copies of one formula.
    fn shared(&self, row: i32, col: i32) -> Option<&'a str> {
        if row < 1 || col < 1 || row > LAST_ROW || col > LAST_COL {
            return None;
        }
        let ws = self.wb.model().workbook.worksheets.get(self.sheet as usize)?;
        let f = ws.sheet_data.cell(row, col)?.get_formula()?;
        ws.shared_formulas.get(f as usize).map(String::as_str)
    }

    fn value(&self, row: i32, col: i32) -> Scalar {
        self.wb.value(self.sheet, row, col).unwrap_or(Scalar::Empty)
    }

    /// The text of the formula of a cell as typed.
    fn input(&self, row: i32, col: i32) -> String {
        self.wb.input(self.sheet, row, col).unwrap_or_default()
    }

    fn wanted(&self, rule: ErrorRule, row: i32, col: i32) -> bool {
        self.rules.contains(&rule)
            && !self.ignored.iter().any(|i| i.range.contains(row, col) && i.flags.iter().any(|f| f == rule.flag()))
    }

    /// The rule a cell breaks first.
    fn check(&mut self, row: i32, col: i32) -> Option<CellError> {
        let found = |rule, fix| Some(CellError { row, col, rule, fix });
        let bridge = self.wb.bridges().contains_key(&(self.sheet, row, col));
        let formula = self.shared(row, col);
        if formula.is_some() || bridge {
            if self.wanted(ErrorRule::EvalError, row, col) && matches!(self.value(row, col), Scalar::Error(_)) {
                return found(ErrorRule::EvalError, None);
            }
        }
        if bridge {
            return None;
        }
        if self.wanted(ErrorRule::CalculatedColumn, row, col) {
            if let Some(fix) = self.column_mismatch(row, col, formula) {
                return found(ErrorRule::CalculatedColumn, Some(fix));
            }
        }
        let Some(formula) = formula else {
            let text_rules = self.rules.contains(&ErrorRule::NumberAsText) || self.rules.contains(&ErrorRule::TwoDigitYear);
            if !text_rules {
                return None;
            }
            let Scalar::Text(text) = self.value(row, col) else { return None };
            if self.wanted(ErrorRule::NumberAsText, row, col) && parse_number(&text).is_some() {
                return found(ErrorRule::NumberAsText, None);
            }
            if self.wanted(ErrorRule::TwoDigitYear, row, col) && full_year(&text, 20).is_some() {
                return found(ErrorRule::TwoDigitYear, None);
            }
            return None;
        };
        if self.wanted(ErrorRule::Inconsistent, row, col) {
            if let Some(fix) = self.inconsistent(row, col, formula) {
                return found(ErrorRule::Inconsistent, Some(fix));
            }
        }
        if self.wanted(ErrorRule::OmitsCells, row, col) {
            if let Some(fix) = self.omits(row, col) {
                return found(ErrorRule::OmitsCells, Some(fix));
            }
        }
        if self.wanted(ErrorRule::Unlocked, row, col) && !self.wb.is_locked(self.sheet, row, col) {
            return found(ErrorRule::Unlocked, None);
        }
        if self.wanted(ErrorRule::EmptyReference, row, col) && self.reads_empty(row, col) {
            return found(ErrorRule::EmptyReference, None);
        }
        None
    }

    fn inconsistent(&self, row: i32, col: i32, formula: &str) -> Option<String> {
        for (dr, dc) in [(1, 0), (0, 1)] {
            let (Some(before), Some(after)) = (self.shared(row - dr, col - dc), self.shared(row + dr, col + dc)) else { continue };
            if before == after && before != formula {
                // A total between two runs of one formula is meant to differ.
                let input = self.input(row, col).to_uppercase();
                if input.starts_with("=SUM(") || input.starts_with("=SUBTOTAL(") {
                    return None;
                }
                return Some(offset_refs(&self.input(row - dr, col - dc), dr, dc));
            }
        }
        None
    }

    fn column_mismatch(&mut self, row: i32, col: i32, formula: Option<&str>) -> Option<String> {
        let &(first, last, ..) = self.tables.iter().find(|t| (t.0..=t.1).contains(&row) && (t.2..=t.3).contains(&col))?;
        if last - first < 2 {
            return None;
        }
        if !self.columns.contains_key(&(first, col)) {
            let step = ((last - first + 1) / COLUMN_SAMPLE).max(1);
            let mut counts: HashMap<&str, (usize, i32)> = HashMap::new();
            let mut filled = 0;
            for r in (first..=last).step_by(step as usize) {
                match self.shared(r, col) {
                    Some(f) => {
                        counts.entry(f).or_insert((0, r)).0 += 1;
                        filled += 1;
                    }
                    None if self.value(r, col) != Scalar::Empty => filled += 1,
                    None => {}
                }
            }
            let main = counts.into_iter().max_by_key(|(_, (n, r))| (*n, -r));
            let main = main.filter(|(_, (n, _))| *n > 1 && *n * 2 > filled).map(|(f, (_, r))| (f.to_string(), r));
            self.columns.insert((first, col), main);
        }
        let (main, at) = self.columns[&(first, col)].as_ref()?;
        let differs = match formula {
            Some(f) => f != main,
            None => self.value(row, col) != Scalar::Empty,
        };
        differs.then(|| offset_refs(&self.input(*at, col), row - at, 0))
    }

    /// The formula with its range extended over the numbers it leaves out.
    fn omits(&self, row: i32, col: i32) -> Option<String> {
        let input = self.input(row, col);
        let (name, argument) = input.strip_prefix('=')?.strip_suffix(')')?.split_once('(')?;
        let summed = ["SUM", "AVERAGE", "COUNT", "COUNTA", "MIN", "MAX", "PRODUCT", "MEDIAN", "STDEV", "VAR"];
        if !summed.iter().any(|f| name.eq_ignore_ascii_case(f)) {
            return None;
        }
        let (start, end) = argument.split_once(':')?;
        let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '$');
        if !plain(start) || !plain(end) {
            return None;
        }
        let span = ref_spans(&format!("={argument}")).into_iter().next()?;
        let down = span.c0 == col && span.c1 == col && span.r1 > span.r0 && row > span.r1 + 1;
        let right = span.r0 == row && span.r1 == row && span.c1 > span.c0 && col > span.c1 + 1;
        if !down && !right {
            return None;
        }
        let (from, to) = if down { (span.r1 + 1, row) } else { (span.c1 + 1, col) };
        let mut last = from - 1;
        for i in from..to.min(from + MAX_GAP) {
            let (r, c) = if down { (i, col) } else { (row, i) };
            if self.shared(r, c).is_some() || !matches!(self.value(r, c), Scalar::Number(_)) {
                break;
            }
            last = i;
        }
        if last < from {
            return None;
        }
        let column: String = end.chars().filter(|c| *c == '$' || c.is_ascii_alphabetic()).collect();
        let column = column.trim_end_matches('$');
        let row_part = &end[column.len()..];
        if column.is_empty() || row_part.is_empty() {
            return None;
        }
        let end = if down {
            format!("{column}{}{last}", if row_part.starts_with('$') { "$" } else { "" })
        } else {
            format!("{}{}{row_part}", if column.starts_with('$') { "$" } else { "" }, column_name(last))
        };
        Some(format!("={name}({start}:{end})"))
    }

    fn reads_empty(&self, row: i32, col: i32) -> bool {
        self.wb.model().cell_precedents(self.sheet, row, col).iter().any(|a| {
            a.row1 == a.row2
                && a.column1 == a.column2
                && !self.wb.bridges().contains_key(&(a.sheet, a.row1, a.column1))
                && self.wb.value(a.sheet, a.row1, a.column1).is_ok_and(|v| v == Scalar::Empty)
                && self.wb.input(a.sheet, a.row1, a.column1).is_ok_and(|i| i.is_empty())
        })
    }
}

/// A number typed as text: its value, and the format that shows it as typed
/// (`None`: General).
pub(crate) fn parse_number(text: &str) -> Option<(f64, Option<&'static str>)> {
    let text = text.trim();
    let (body, percent) = match text.strip_suffix('%') {
        Some(body) => (body, true),
        None => (text, false),
    };
    let unsigned = body.strip_prefix(['+', '-']).unwrap_or(body);
    if !unsigned.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let integer = unsigned.split(['.', 'e', 'E']).next()?;
    let grouped = integer.contains(',');
    if grouped {
        let mut groups = integer.split(',');
        let head = groups.next()?;
        if head.is_empty() || head.len() > 3 || !groups.all(|g| g.len() == 3) {
            return None;
        }
    }
    if body.matches(',').count() != integer.matches(',').count() {
        return None;
    }
    let number: f64 = body.replace(',', "").parse().ok().filter(|n: &f64| n.is_finite())?;
    let decimals = unsigned.contains('.');
    let format = match (percent, grouped) {
        (true, _) => Some(if decimals { "0.00%" } else { "0%" }),
        (false, true) => Some(if decimals { "#,##0.00" } else { "#,##0" }),
        (false, false) => None,
    };
    Some((if percent { number / 100.0 } else { number }, format))
}

/// A date typed as text with a two-digit year, with `century` (19 or 20) put in.
pub(crate) fn full_year(text: &str, century: u8) -> Option<String> {
    let text = text.trim();
    let separator = ['/', '-', '.'].into_iter().find(|s| text.contains(*s))?;
    let parts: Vec<&str> = text.split(separator).collect();
    let [a, b, c] = parts[..] else { return None };
    let number = |s: &str| (!s.is_empty() && s.len() <= 2 && s.bytes().all(|d| d.is_ascii_digit())).then(|| s.parse::<u8>().ok()).flatten();
    let (x, y, z) = (number(a)?, number(b)?, number(c)?);
    let day = |m: u8, d: u8| (1..=12).contains(&m) && (1..=31).contains(&d);
    // Month/day/year with slashes, year-month-day otherwise (or when the first
    // number is no month).
    if separator == '/' && c.len() == 2 && day(x, y) {
        Some(format!("{a}/{b}/{century}{c}"))
    } else if a.len() == 2 && day(y, z) {
        Some(format!("{century}{a}{separator}{b}{separator}{c}"))
    } else {
        None
    }
}

impl Workbook {
    /// The errors of the cells of `range`, row by row.
    pub fn check_errors(&self, sheet: u32, range: CellRange, rules: &[ErrorRule]) -> Result<Vec<CellError>> {
        let r = range.normalized();
        let data = &self.model().workbook.worksheet(sheet)?.sheet_data;
        let mut checker = Checker::new(self, sheet, rules);
        let mut out = Vec::new();
        if rules.is_empty() {
            return Ok(out);
        }
        let mut rows = data.rows();
        rows.retain(|row| (r.r0..=r.r1).contains(row));
        rows.sort_unstable();
        for row in rows {
            for (col, _) in data.cells_in_row_between(row, r.c0, r.c1) {
                out.extend(checker.check(row, col));
            }
        }
        Ok(out)
    }

    /// The errors of a sheet from `from_row` on, stopping at the end of the row
    /// where about `max_cells` cells have been looked at. The caller goes on
    /// from `next_row`, or stops: a long sheet never holds the workbook.
    pub fn scan_errors(&self, sheet: u32, from_row: i32, max_cells: usize, rules: &[ErrorRule]) -> Result<ErrorScan> {
        let data = &self.model().workbook.worksheet(sheet)?.sheet_data;
        let mut rows = data.rows();
        rows.retain(|row| *row >= from_row);
        rows.sort_unstable();
        let mut checker = Checker::new(self, sheet, rules);
        let (mut errors, mut seen) = (Vec::new(), 0);
        for row in rows {
            if seen >= max_cells.max(1) || rules.is_empty() {
                return Ok(ErrorScan { errors, next_row: (!rules.is_empty()).then_some(row) });
            }
            let mut columns = data.columns_in_row(row);
            columns.sort_unstable();
            seen += columns.len();
            errors.extend(columns.into_iter().filter_map(|col| checker.check(row, col)));
        }
        Ok(ErrorScan { errors, next_row: None })
    }

    /// Applies the fix of `rule` to every cell of `range` that breaks it, as one
    /// action. `century` (19 or 20) is for two-digit years.
    pub fn fix_errors(&mut self, sheet: u32, range: CellRange, rule: ErrorRule, century: u8) -> Result<RecalcStats> {
        let cells = self.check_errors(sheet, range, &[rule])?;
        self.as_one_step(|wb| {
            for e in cells {
                let at = CellRange { r0: e.row, c0: e.col, r1: e.row, c1: e.col };
                match rule {
                    ErrorRule::NumberAsText => {
                        wb.guard(sheet, at, Guard::Content)?;
                        let Scalar::Text(text) = wb.value(sheet, e.row, e.col)? else { continue };
                        let Some((number, format)) = parse_number(&text) else { continue };
                        let current = wb.model().get_style_for_cell(sheet, e.row, e.col)?.num_fmt;
                        if current == "@" || (format.is_some() && current.eq_ignore_ascii_case("general")) {
                            wb.um.update_range_style(&at.area(sheet), "num_fmt", format.unwrap_or("general"))?;
                        }
                        wb.write_input(sheet, e.row, e.col, &number.to_string(), true)?;
                    }
                    ErrorRule::TwoDigitYear => {
                        wb.guard(sheet, at, Guard::Content)?;
                        let Scalar::Text(text) = wb.value(sheet, e.row, e.col)? else { continue };
                        let Some(full) = full_year(&text, century) else { continue };
                        wb.write_input(sheet, e.row, e.col, &format!("'{full}"), true)?;
                    }
                    ErrorRule::Unlocked => {
                        wb.set_locked(sheet, at, true)?;
                    }
                    _ => {
                        let Some(formula) = e.fix else { continue };
                        wb.guard(sheet, at, Guard::Content)?;
                        wb.write_input(sheet, e.row, e.col, &formula, true)?;
                    }
                }
            }
            Ok(())
        })
    }

    /// 오류 무시: stops showing these rules' errors for the cells of `range`.
    pub fn ignore_errors(&mut self, sheet: u32, range: CellRange, rules: &[ErrorRule]) -> Result<()> {
        self.model().workbook.worksheet(sheet)?;
        let entry = IgnoredError {
            sheet,
            range: range.normalized(),
            flags: rules.iter().map(|r| r.flag().to_string()).collect(),
        };
        if entry.flags.is_empty() || self.ignored_errors.contains(&entry) {
            return Ok(());
        }
        let start = self.begin();
        self.ignored_errors.push(entry);
        self.commit(start)?;
        Ok(())
    }

    /// 무시한 오류 다시 설정, for one sheet.
    pub fn reset_ignored_errors(&mut self, sheet: u32) -> Result<()> {
        let start = self.begin();
        self.ignored_errors.retain(|i| i.sheet != sheet);
        self.commit(start)?;
        Ok(())
    }

    pub fn ignored_errors(&self) -> &[IgnoredError] {
        &self.ignored_errors
    }

    /// The `<ignoredErrors>` element of a sheet; empty when there is none.
    pub(crate) fn ignored_errors_xml(&self, sheet: u32) -> String {
        let cell = |r: i32, c: i32| format!("{}{r}", column_name(c));
        let mut by_flags: Vec<(&[String], Vec<String>)> = Vec::new();
        for i in self.ignored_errors.iter().filter(|i| i.sheet == sheet) {
            let r = i.range;
            let mut text = cell(r.r0, r.c0);
            if (r.r0, r.c0) != (r.r1, r.c1) {
                text = format!("{text}:{}", cell(r.r1, r.c1));
            }
            match by_flags.iter_mut().find(|(flags, _)| *flags == i.flags.as_slice()) {
                Some((_, ranges)) => ranges.push(text),
                None => by_flags.push((&i.flags, vec![text])),
            }
        }
        if by_flags.is_empty() {
            return String::new();
        }
        let items: String = by_flags
            .iter()
            .map(|(flags, ranges)| {
                let attributes: String = FLAGS.iter().filter(|f| flags.iter().any(|x| x == *f)).map(|f| format!(" {f}=\"1\"")).collect();
                format!("<ignoredError sqref=\"{}\"{attributes}/>", ranges.join(" "))
            })
            .collect();
        format!("<ignoredErrors>{items}</ignoredErrors>")
    }

    /// Reads the `ignoredErrors` of the sheets of an xlsx file.
    pub(crate) fn import_ignored_errors<'a>(&mut self, sheets: impl Iterator<Item = (u32, &'a str)>) {
        for (sheet, xml) in sheets {
            let Ok(doc) = roxmltree::Document::parse(xml) else { continue };
            for node in doc.descendants().filter(|n| n.tag_name().name() == "ignoredError") {
                let flags: Vec<String> = FLAGS
                    .iter()
                    .filter(|f| matches!(node.attribute(**f), Some("1" | "true")))
                    .map(|f| f.to_string())
                    .collect();
                if flags.is_empty() {
                    continue;
                }
                for part in node.attribute("sqref").unwrap_or_default().split_whitespace() {
                    let Some((_, r0, c0, r1, c1)) = crate::extras::parse_range(part) else { continue };
                    self.ignored_errors.push(IgnoredError { sheet, range: CellRange { r0, c0, r1, c1 }, flags: flags.clone() });
                }
            }
        }
    }

    /// Rows or columns inserted or deleted: ignored cells stay ignored.
    pub(crate) fn shift_ignored_errors(&mut self, sheet: u32, axis: Axis, at: i32, count: i32) {
        self.ignored_errors.retain_mut(|i| {
            if i.sheet != sheet {
                return true;
            }
            let r = &mut i.range;
            let (first, last, max) = match axis {
                Axis::Row => (&mut r.r0, &mut r.r1, LAST_ROW),
                _ => (&mut r.c0, &mut r.c1, LAST_COL),
            };
            // A whole column (or row) stays one.
            if *first == 1 && *last == max {
                return true;
            }
            let moved = |v: i32, deleted: i32| match v {
                v if v < at => v,
                v if count < 0 && v < at - count => deleted,
                v => (v + count).min(max),
            };
            (*first, *last) = (moved(*first, at), moved(*last, at - 1));
            *first <= *last
        });
    }

    pub(crate) fn ignored_errors_after_sheet_delete(&mut self, sheet: u32) {
        self.ignored_errors.retain(|i| i.sheet != sheet);
        for i in &mut self.ignored_errors {
            if i.sheet > sheet {
                i.sheet -= 1;
            }
        }
    }
}

#[cfg(test)]
#[path = "error_check_tests.rs"]
mod tests;
