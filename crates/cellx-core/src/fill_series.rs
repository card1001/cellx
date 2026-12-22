//! 홈 → 채우기 → 계열: the Series dialog. Each row or column of the selection is a
//! series of its own that starts at its first cell.

use ironcalc_base::formatter::lexer::is_likely_date_number_format;
use ironcalc_base::types::{ArrayKind, Cell};
use serde::{Deserialize, Serialize};

use crate::datatools::{date_serial, number_of};
use crate::error::{CellxError, Result};
use crate::refs::{LAST_COL, LAST_ROW};
use crate::sheetopts::Guard;
use crate::value::Scalar;
use crate::workbook::{CellRange, RecalcStats, Workbook};

/// About three whole columns: more than this in one step would take gigabytes of undo history.
const MAX_CELLS: usize = 3_200_000;
/// 9999-12-31 in the 1900 date system.
const LAST_DATE: i64 = 2_958_465;
/// Days between the 1900 and the 1904 date systems.
const DAYS_1904: i64 = 1462;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum SeriesKind {
    Linear,
    Growth,
    Date,
    AutoFill,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum DateUnit {
    #[default]
    Day,
    Weekday,
    Month,
    Year,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SeriesOptions {
    /// true: down each column (열), false: across each row (행).
    pub by_columns: bool,
    pub kind: SeriesKind,
    #[serde(default)]
    pub unit: DateUnit,
    /// 단계 값, as typed.
    #[serde(default)]
    pub step: String,
    /// 정지 값, as typed: a number or a date. Empty: none.
    #[serde(default)]
    pub stop: String,
    /// 추세: fits the values already there; step and stop are not used.
    #[serde(default)]
    pub trend: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct SeriesResult {
    pub filled: usize,
    pub stats: RecalcStats,
}

/// What the dialog starts with.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SeriesDefaults {
    pub by_columns: bool,
    pub date: bool,
    pub step: f64,
}

fn calc(message: &str) -> CellxError {
    CellxError::Calc(message.into())
}

// ------------------------------------------------------------ dates (1900 system, with its 29 February 1900)

fn civil_of(serial: i64) -> (i64, i64, i64) {
    if serial == 60 {
        return (1900, 2, 29);
    }
    // Howard Hinnant's civil_from_days; serial 25569 is 1970-01-01.
    let z = serial - 25569 + i64::from(serial < 60) + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn serial_of(y: i64, m: i64, d: i64) -> i64 {
    if (y, m, d) == (1900, 2, 29) {
        return 60;
    }
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468 + 25569;
    if days < 61 { days - 1 } else { days }
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        4 | 6 | 9 | 11 => 30,
        2 if y == 1900 || (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        _ => 31,
    }
}

/// `months` after a date. A day the month does not have becomes its last day.
fn add_months(serial: i64, months: i64) -> Option<i64> {
    let (y, m, d) = civil_of(serial);
    let total = y.checked_mul(12)?.checked_add(m - 1)?.checked_add(months)?;
    let (y, m) = (total.div_euclid(12), total.rem_euclid(12) + 1);
    (1900..=9999).contains(&y).then(|| serial_of(y, m, d.min(days_in_month(y, m))))
}

/// The `n`th Monday-to-Friday day after (before, when negative) a date.
fn add_weekdays(serial: i64, n: i64) -> Option<i64> {
    if n == 0 {
        return Some(serial);
    }
    let dow = |s: i64| (s - 2).rem_euclid(7); // Monday 0
    let mut s = serial;
    if dow(s) > 4 {
        // Counting starts from the weekday on the other side of the weekend.
        s = if n > 0 { s - (dow(s) - 4) } else { s + (7 - dow(s)) };
    }
    let at = dow(s) + n;
    (s - dow(s)).checked_add(at.div_euclid(5).checked_mul(7)?)?.checked_add(at.rem_euclid(5))
}

// ------------------------------------------------------------ series values

struct Plan {
    kind: SeriesKind,
    unit: DateUnit,
    step: f64,
    stop: Option<f64>,
    date1904: bool,
}

impl Plan {
    /// The `i`th value after `start`, always worked out from `start` so that
    /// nothing accumulates: 1/31, 2/28, 3/31.
    fn value(&self, start: f64, i: usize) -> Option<f64> {
        let v = match self.kind {
            SeriesKind::Growth => start * self.step.powi(i as i32),
            SeriesKind::Date => {
                let shift = if self.date1904 { DAYS_1904 } else { 0 };
                let time = start - start.floor();
                let day = start.floor() as i64 + shift;
                let n = (self.step as i64).checked_mul(i as i64)?;
                let v = match self.unit {
                    DateUnit::Day => start + self.step * i as f64 + shift as f64,
                    DateUnit::Weekday => add_weekdays(day, n)? as f64 + time,
                    DateUnit::Month => add_months(day, n)? as f64 + time,
                    DateUnit::Year => add_months(day, n.checked_mul(12)?)? as f64 + time,
                };
                if v < shift as f64 || v >= (LAST_DATE + 1) as f64 {
                    return None;
                }
                v - shift as f64
            }
            _ => start + self.step * i as f64,
        };
        v.is_finite().then_some(v)
    }

    /// Whether `v` is past the stop value. A hair of tolerance keeps 0.3 in 0.1, 0.2, 0.3.
    fn past(&self, start: f64, v: f64) -> bool {
        let Some(stop) = self.stop else { return false };
        if self.kind == SeriesKind::Growth {
            let slack = stop.abs() * 1e-9;
            if self.step < 0.0 {
                // The sign alternates: the size is what grows or shrinks.
                return if self.step < -1.0 { v.abs() > stop.abs() + slack } else { v.abs() < stop.abs() - slack };
            }
            return if start * self.step >= start { v > stop + slack } else { v < stop - slack };
        }
        let slack = self.step.abs() * 1e-9;
        if self.step >= 0.0 { v > stop + slack } else { v < stop - slack }
    }

    /// Whether the series stays where it starts and so never gets to a stop value.
    fn constant(&self, start: f64) -> bool {
        self.value(start, 1) == Some(start) || (self.kind == SeriesKind::Growth && self.step == -1.0)
    }
}

/// Least squares over (position, value); returns the fitted value at each position.
fn fit(points: &[(usize, f64)]) -> (f64, f64) {
    let n = points.len() as f64;
    let mx = points.iter().map(|p| p.0 as f64).sum::<f64>() / n;
    let my = points.iter().map(|p| p.1).sum::<f64>() / n;
    let sxy: f64 = points.iter().map(|p| (p.0 as f64 - mx) * (p.1 - my)).sum();
    let sxx: f64 = points.iter().map(|p| (p.0 as f64 - mx).powi(2)).sum();
    let slope = sxy / sxx;
    (slope, my - slope * mx)
}

struct Line {
    /// Cells written, one row or one column wide.
    range: CellRange,
    /// Value and style index of each.
    cells: Vec<(f64, i32)>,
}

impl Workbook {
    /// A typed number or date.
    fn typed_number(&self, text: &str) -> Option<f64> {
        if let Some(v) = number_of(text) {
            return v.is_finite().then_some(v);
        }
        let v = date_serial(text)?;
        // 2026-02-31 is no date.
        let day: i64 = text.trim().trim_end_matches('.').rsplit(['-', '.', '/']).next()?.trim().parse().ok()?;
        if civil_of(v as i64).2 != day {
            return None;
        }
        Some(if self.date1904() { v - DAYS_1904 as f64 } else { v })
    }

    /// Checks that `r` can be overwritten as a whole: protection, data tables, merged
    /// cells and array formulas. Returns how many of its cells hold something.
    pub(crate) fn check_overwrite(&self, sheet: u32, r: CellRange) -> Result<usize> {
        self.guard(sheet, r, Guard::Content)?;
        if self.data_tables.iter().any(|t| t.sheet == sheet && t.results().intersects(&r)) {
            return Err(calc("데이터 표의 일부를 변경할 수 없습니다."));
        }
        let ws = self.model().workbook.worksheet(sheet)?;
        if ws.merged_cells.iter().any(|m| {
            r.intersects(&CellRange { r0: m.row, c0: m.column, r1: m.row + m.height - 1, c1: m.column + m.width - 1 })
        }) {
            return Err(calc("병합된 셀이 있는 범위에는 할 수 없습니다. 먼저 병합을 해제하세요."));
        }
        let mut used = 0;
        for row in r.r0..=r.r1 {
            for col in r.c0..=r.c1 {
                let Some(cell) = ws.cell(row, col) else { continue };
                let whole = match &*cell {
                    Cell::EmptyCell { .. } => continue,
                    Cell::SpillCell { a, .. } => r.contains(a.0, a.1),
                    Cell::ArrayFormula { r: (w, h), kind: ArrayKind::Cse, .. } => r.contains(row + h - 1, col + w - 1),
                    _ => true,
                };
                if !whole {
                    return Err(calc("배열의 일부를 변경할 수 없습니다."));
                }
                used += 1;
            }
        }
        Ok(used)
    }

    /// Empties cells that are about to be written (see [`Self::check_overwrite`]).
    pub(crate) fn clear_for_overwrite(&mut self, sheet: u32, r: CellRange) -> Result<()> {
        self.um.range_clear_contents(&r.area(sheet))?;
        if !self.bridges.is_empty() {
            self.bridges.retain(|(s, row, col), _| !(*s == sheet && r.contains(*row, *col)));
        }
        Ok(())
    }

    fn number_at(&self, sheet: u32, row: i32, col: i32) -> Option<f64> {
        match self.value(sheet, row, col) {
            Ok(Scalar::Number(n)) => Some(n),
            _ => None,
        }
    }

    /// What Excel's dialog would propose for a selection: along its longer side, by the
    /// difference of the first two cells, as dates when the first cell is one.
    pub fn series_defaults(&self, sheet: u32, range: CellRange) -> Result<SeriesDefaults> {
        let r = range.normalized();
        let by_columns = r.r1 - r.r0 >= r.c1 - r.c0;
        let first = self.number_at(sheet, r.r0, r.c0);
        let (r2, c2) = if by_columns { (r.r0 + 1, r.c0) } else { (r.r0, r.c0 + 1) };
        let second = if r.contains(r2, c2) { self.number_at(sheet, r2, c2) } else { None };
        let step = match (first, second) {
            // 0.3 - 0.2 is 0.09999999999999998.
            (Some(a), Some(b)) => format!("{:.10}", b - a).parse().ok().filter(|s| *s != 0.0).unwrap_or(1.0),
            _ => 1.0,
        };
        let date = first.is_some() && is_likely_date_number_format(&self.model().get_style_for_cell(sheet, r.r0, r.c0)?.num_fmt);
        Ok(SeriesDefaults { by_columns, date, step })
    }

    /// 연속 데이터: fills the selection, or up to the stop value from a single row or
    /// column of start cells. One undo step.
    pub fn fill_series(&mut self, sheet: u32, range: CellRange, o: &SeriesOptions) -> Result<SeriesResult> {
        let r = range.normalized();
        let len = if o.by_columns { r.r1 - r.r0 + 1 } else { r.c1 - r.c0 + 1 } as usize;
        let trend = o.trend && matches!(o.kind, SeriesKind::Linear | SeriesKind::Growth);
        let computed = !trend && o.kind != SeriesKind::AutoFill;
        let stop = match o.stop.trim() {
            "" => None,
            t => Some(self.typed_number(t).ok_or_else(|| calc("정지 값이 올바르지 않습니다. 숫자나 날짜(예: 2026-12-31)를 입력하세요."))?),
        };
        if len == 1 && !(computed && stop.is_some()) {
            return Err(calc("채울 범위를 선택하거나 정지 값을 입력하세요."));
        }
        if o.kind == SeriesKind::AutoFill {
            return self.series_auto_fill(sheet, r, o.by_columns);
        }
        let mut plan = Plan { kind: o.kind, unit: o.unit, step: 0.0, stop, date1904: self.date1904() };
        if computed {
            plan.step = number_of(&o.step).filter(|s| s.is_finite()).ok_or_else(|| calc("단계 값에 숫자를 입력하세요."))?;
            if o.kind == SeriesKind::Date && o.unit != DateUnit::Day && (plan.step.fract() != 0.0 || plan.step.abs() > 1e6) {
                return Err(calc("평일·월·년 단위의 단계 값은 정수여야 합니다."));
            }
        }
        // A single start cell runs on to the stop value, as far as the sheet goes.
        let last = if o.by_columns { LAST_ROW - r.r0 } else { LAST_COL - r.c0 } as usize;
        let reach = if len == 1 { last } else { len - 1 };

        let lines = if o.by_columns { r.c0..=r.c1 } else { r.r0..=r.r1 };
        let mut out: Vec<Line> = Vec::new();
        let mut total = 0;
        for line in lines {
            let at = |i: usize| if o.by_columns { (r.r0 + i as i32, line) } else { (line, r.c0 + i as i32) };
            let (row0, col0) = at(0);
            let start = self.number_at(sheet, row0, col0);
            if !trend && start.is_none() {
                continue; // no number to start from: Excel leaves the line alone
            }
            let style = self.model().get_cell_style_index(sheet, row0, col0)?;
            let mut cells = Vec::new();
            let first = if trend {
                let points: Vec<(usize, f64)> = (0..len).filter_map(|i| { let (row, col) = at(i); self.number_at(sheet, row, col).map(|v| (i, v)) }).collect();
                if points.len() < 2 {
                    continue;
                }
                let growth = o.kind == SeriesKind::Growth;
                if growth && points.iter().any(|p| p.1 <= 0.0) {
                    return Err(calc("급수 추세는 양수로만 계산할 수 있습니다."));
                }
                let (slope, base) = if growth { fit(&points.iter().map(|p| (p.0, p.1.ln())).collect::<Vec<_>>()) } else { fit(&points) };
                let mut known = points.iter().map(|p| p.0).peekable();
                for i in 0..len {
                    let v = base + slope * i as f64;
                    let v = if growth { v.exp() } else { v };
                    if !v.is_finite() {
                        break;
                    }
                    let own = known.next_if_eq(&i).is_some();
                    let (row, col) = at(i);
                    cells.push((v, if own { self.model().get_cell_style_index(sheet, row, col)? } else { style }));
                }
                0
            } else {
                let start = start.unwrap_or_default();
                if len == 1 && plan.constant(start) {
                    return Err(calc("이 단계 값으로는 정지 값에 이를 수 없습니다."));
                }
                for i in 1..=reach {
                    match plan.value(start, i) {
                        Some(v) if !plan.past(start, v) => cells.push((v, style)),
                        _ => break,
                    }
                }
                1
            };
            if cells.is_empty() {
                continue;
            }
            total += cells.len();
            if total > MAX_CELLS {
                return Err(calc("한 번에 채울 수 있는 셀 수를 넘었습니다. 범위를 줄이세요."));
            }
            let (a, b) = (at(first), at(first + cells.len() - 1));
            out.push(Line { range: CellRange { r0: a.0, c0: a.1, r1: b.0, c1: b.1 }, cells });
        }
        if out.is_empty() {
            return Err(calc(if trend { "추세를 계산하려면 숫자가 두 개 이상 있어야 합니다." } else { "채울 셀이 없습니다. 범위의 첫 셀에 숫자나 날짜가 있는지, 단계 값과 정지 값이 맞는지 확인하세요." }));
        }
        for l in &out {
            self.check_overwrite(sheet, l.range)?;
        }
        let start = self.begin();
        if let Err(e) = self.write_lines(sheet, out, total) {
            self.roll_back(start);
            return Err(e);
        }
        Ok(SeriesResult { filled: total, stats: self.commit(start)? })
    }

    fn write_lines(&mut self, sheet: u32, lines: Vec<Line>, total: usize) -> Result<()> {
        let mut cells = Vec::with_capacity(total);
        for l in lines {
            self.clear_for_overwrite(sheet, l.range)?;
            let down = l.range.c0 == l.range.c1;
            for (i, (v, s)) in l.cells.into_iter().enumerate() {
                let i = i as i32;
                let (row, col) = if down { (l.range.r0 + i, l.range.c0) } else { (l.range.r0, l.range.c0 + i) };
                cells.push((row, col, Some(Cell::NumberCell { v, s })));
            }
        }
        self.um.set_cells(sheet, cells)?;
        Ok(())
    }

    /// 자동 채우기: each line repeats or continues its leading filled cells, as the fill handle does.
    fn series_auto_fill(&mut self, sheet: u32, r: CellRange, by_columns: bool) -> Result<SeriesResult> {
        let mut jobs = Vec::new();
        let mut filled = 0;
        let (len, lines) = if by_columns { (r.r1 - r.r0 + 1, r.c0..=r.c1) } else { (r.c1 - r.c0 + 1, r.r0..=r.r1) };
        for line in lines {
            let mut n = 0;
            while n < len {
                let (row, col) = if by_columns { (r.r0 + n, line) } else { (line, r.c0 + n) };
                if self.model().is_empty_cell(sheet, row, col)? {
                    break;
                }
                n += 1;
            }
            if n == 0 || n == len {
                continue;
            }
            let (source, target, rest) = if by_columns {
                let t = CellRange { r0: r.r0, c0: line, r1: r.r1, c1: line };
                (CellRange { r1: r.r0 + n - 1, ..t }, t, CellRange { r0: r.r0 + n, ..t })
            } else {
                let t = CellRange { r0: line, c0: r.c0, r1: line, c1: r.c1 };
                (CellRange { c1: r.c0 + n - 1, ..t }, t, CellRange { c0: r.c0 + n, ..t })
            };
            filled += (len - n) as usize;
            if filled > MAX_CELLS {
                return Err(calc("한 번에 채울 수 있는 셀 수를 넘었습니다. 범위를 줄이세요."));
            }
            self.check_overwrite(sheet, rest)?;
            jobs.push((source, target));
        }
        if jobs.is_empty() {
            return Err(calc("채울 셀이 없습니다. 범위의 앞쪽 셀에 값을 넣고 채울 빈 셀까지 선택하세요."));
        }
        let start = self.begin();
        for (source, target) in jobs {
            if let Err(e) = self.auto_fill_cells(sheet, source, target) {
                self.roll_back(start);
                return Err(e);
            }
        }
        Ok(SeriesResult { filled, stats: self.commit(start)? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(cells: &[(i32, i32, &str)]) -> Workbook {
        let mut wb = Workbook::new().unwrap();
        let cells: Vec<_> = cells.iter().map(|(r, c, v)| (*r, *c, v.to_string())).collect();
        wb.set_inputs(0, &cells).unwrap();
        wb
    }

    fn rg(r0: i32, c0: i32, r1: i32, c1: i32) -> CellRange {
        CellRange { r0, c0, r1, c1 }
    }

    fn opts(kind: SeriesKind, step: &str, stop: &str) -> SeriesOptions {
        SeriesOptions { by_columns: true, kind, unit: DateUnit::Day, step: step.into(), stop: stop.into(), trend: false }
    }

    fn dates(unit: DateUnit, step: &str, stop: &str) -> SeriesOptions {
        SeriesOptions { unit, ..opts(SeriesKind::Date, step, stop) }
    }

    fn numbers(wb: &Workbook, col: i32, rows: std::ops::RangeInclusive<i32>) -> Vec<f64> {
        rows.map(|r| wb.number_at(0, r, col).unwrap_or(f64::NAN)).collect()
    }

    fn day(text: &str) -> f64 {
        date_serial(text).unwrap()
    }

    #[test]
    fn date_helpers_round_trip() {
        for s in (1..200).chain(45_000..47_000).chain([LAST_DATE]) {
            let (y, m, d) = civil_of(s);
            assert_eq!(serial_of(y, m, d), s);
        }
        assert_eq!(civil_of(46023), (2026, 1, 1));
        assert_eq!((civil_of(59), civil_of(61)), ((1900, 2, 28), (1900, 3, 1)));
    }

    #[test]
    fn linear_and_growth_stop_at_the_stop_value() {
        let mut wb = book(&[(1, 1, "0.1"), (1, 2, "2")]);
        // One start cell runs on to the stop value; 0.1 * 3 is a hair over 0.3.
        let r = wb.fill_series(0, rg(1, 1, 1, 1), &opts(SeriesKind::Linear, "0.1", "0.3")).unwrap();
        assert_eq!(r.filled, 2);
        assert_eq!(wb.input(0, 4, 1).unwrap(), "");
        // Inside a selection the rest is left alone past the stop value.
        wb.set_input(0, 6, 2, "keep").unwrap();
        wb.fill_series(0, rg(1, 2, 6, 2), &opts(SeriesKind::Growth, "3", "60")).unwrap();
        assert_eq!(numbers(&wb, 2, 1..=4), vec![2.0, 6.0, 18.0, 54.0]);
        assert_eq!((wb.input(0, 5, 2).unwrap(), wb.input(0, 6, 2).unwrap()), (String::new(), "keep".into()));
        // Downwards.
        wb.set_input(0, 1, 3, "10").unwrap();
        wb.fill_series(0, rg(1, 3, 1, 3), &opts(SeriesKind::Linear, "-4", "0")).unwrap();
        assert_eq!(numbers(&wb, 3, 1..=3), vec![10.0, 6.0, 2.0]);
        assert_eq!(wb.input(0, 4, 3).unwrap(), "");
        assert!(wb.fill_series(0, rg(1, 3, 1, 3), &opts(SeriesKind::Linear, "0", "20")).is_err());
        assert!(wb.fill_series(0, rg(1, 3, 1, 3), &opts(SeriesKind::Linear, "1", "")).is_err());
    }

    #[test]
    fn months_count_from_the_start_date() {
        let mut wb = book(&[(1, 1, "2026-01-31"), (1, 2, "2024-02-29")]);
        wb.fill_series(0, rg(1, 1, 5, 1), &dates(DateUnit::Month, "1", "")).unwrap();
        let expected: Vec<f64> = ["2026-01-31", "2026-02-28", "2026-03-31", "2026-04-30", "2026-05-31"].iter().map(|d| day(d)).collect();
        assert_eq!(numbers(&wb, 1, 1..=5), expected);
        // The date format goes with the values.
        let shown = |wb: &Workbook, r| wb.detail(0, r, 1).unwrap().style.num_fmt;
        assert_eq!(shown(&wb, 2), shown(&wb, 1));
        wb.fill_series(0, rg(1, 2, 1, 2), &dates(DateUnit::Year, "1", "2028-12-31")).unwrap();
        let expected: Vec<f64> = ["2024-02-29", "2025-02-28", "2026-02-28", "2027-02-28", "2028-02-29"].iter().map(|d| day(d)).collect();
        assert_eq!(numbers(&wb, 2, 1..=5), expected);
        assert_eq!(wb.input(0, 6, 2).unwrap(), "");
        assert!(wb.fill_series(0, rg(1, 1, 5, 1), &dates(DateUnit::Month, "0.5", "")).is_err());
        assert!(wb.fill_series(0, rg(1, 1, 5, 1), &dates(DateUnit::Day, "1", "2026-02-31")).is_err());
    }

    #[test]
    fn weekdays_skip_the_weekend() {
        // 2026-01-01 is a Thursday, 2026-01-03 a Saturday.
        let thu = day("2026-01-01") as i64;
        assert_eq!((1..=4).map(|n| add_weekdays(thu, n).unwrap() - thu).collect::<Vec<_>>(), vec![1, 4, 5, 6]);
        assert_eq!((1..=4).map(|n| add_weekdays(thu, -n).unwrap() - thu).collect::<Vec<_>>(), vec![-1, -2, -3, -6]);
        let sat = thu + 2;
        assert_eq!((add_weekdays(sat, 1), add_weekdays(sat, -1)), (Some(sat + 2), Some(sat - 1)));
        let mut wb = book(&[(1, 1, "2026-01-01")]);
        wb.fill_series(0, rg(1, 1, 4, 1), &dates(DateUnit::Weekday, "1", "")).unwrap();
        assert_eq!(numbers(&wb, 1, 2..=4), vec![day("2026-01-02"), day("2026-01-05"), day("2026-01-06")]);
    }

    #[test]
    fn trends_replace_the_values_with_the_fitted_line() {
        let mut wb = book(&[(1, 1, "1"), (2, 1, "3"), (3, 1, "2"), (1, 2, "2"), (2, 2, "4"), (3, 2, "8")]);
        wb.fill_series(0, rg(1, 1, 5, 1), &SeriesOptions { trend: true, ..opts(SeriesKind::Linear, "", "") }).unwrap();
        for (got, want) in numbers(&wb, 1, 1..=5).iter().zip([1.5, 2.0, 2.5, 3.0, 3.5]) {
            assert!((got - want).abs() < 1e-9, "{got} {want}");
        }
        wb.fill_series(0, rg(1, 2, 5, 2), &SeriesOptions { trend: true, ..opts(SeriesKind::Growth, "", "") }).unwrap();
        assert!((wb.number_at(0, 5, 2).unwrap() - 32.0).abs() < 1e-9);
    }

    #[test]
    fn rows_auto_fill_and_undo_as_one_step() {
        let mut wb = book(&[(1, 1, "1"), (2, 1, "10"), (3, 1, "text"), (1, 3, "=A1*100"), (2, 5, "old")]);
        let across = SeriesOptions { by_columns: false, ..opts(SeriesKind::Linear, "2", "") };
        assert_eq!(wb.fill_series(0, rg(1, 1, 3, 5), &across).unwrap().filled, 8);
        assert_eq!((wb.number_at(0, 1, 5), wb.number_at(0, 2, 5)), (Some(9.0), Some(18.0)));
        assert_eq!(wb.input(0, 3, 2).unwrap(), "");
        wb.undo().unwrap();
        assert_eq!((wb.input(0, 1, 3).unwrap(), wb.input(0, 2, 5).unwrap()), ("=A1*100".into(), "old".into()));
        assert_eq!(wb.number_at(0, 1, 3), Some(100.0));
        assert_eq!(wb.input(0, 1, 5).unwrap(), "");
        wb.redo().unwrap();
        assert_eq!(wb.number_at(0, 2, 5), Some(18.0));
        // 자동 채우기: columns with one and two leading cells, one undo step.
        let mut wb = book(&[(1, 1, "1"), (2, 1, "3"), (1, 2, "x")]);
        wb.fill_series(0, rg(1, 1, 4, 2), &opts(SeriesKind::AutoFill, "", "")).unwrap();
        assert_eq!(numbers(&wb, 1, 1..=4), vec![1.0, 3.0, 5.0, 7.0]);
        assert_eq!(wb.input(0, 4, 2).unwrap(), "x");
        wb.undo().unwrap();
        assert_eq!((wb.input(0, 3, 1).unwrap(), wb.input(0, 2, 2).unwrap()), (String::new(), String::new()));
    }

    #[test]
    fn protected_and_merged_cells_refuse_the_whole_fill() {
        let mut wb = book(&[(1, 1, "1"), (1, 2, "1")]);
        wb.merge(0, rg(3, 2, 3, 3), false).unwrap();
        assert!(wb.fill_series(0, rg(1, 1, 4, 2), &opts(SeriesKind::Linear, "1", "")).is_err());
        assert_eq!(wb.input(0, 2, 1).unwrap(), "");
        wb.protect_sheet(0, None, Default::default()).unwrap();
        for kind in [SeriesKind::Linear, SeriesKind::AutoFill] {
            assert!(wb.fill_series(0, rg(1, 1, 4, 1), &opts(kind, "1", "")).is_err());
        }
        assert_eq!(wb.input(0, 2, 1).unwrap(), "");
    }

    #[test]
    fn the_dialog_starts_from_the_selection() {
        let wb = book(&[(1, 1, "0.2"), (2, 1, "0.3"), (1, 2, "2026-01-01")]);
        assert_eq!(wb.series_defaults(0, rg(1, 1, 5, 1)).unwrap(), SeriesDefaults { by_columns: true, date: false, step: 0.1 });
        assert_eq!(wb.series_defaults(0, rg(1, 2, 1, 6)).unwrap(), SeriesDefaults { by_columns: false, date: true, step: 1.0 });
    }
}
