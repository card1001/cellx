//! 데이터 → 통합: combines ranges of any sheets into one block, by position or by
//! the labels in their top row and/or left column. The result is values.

use std::collections::HashMap;

use ironcalc_base::types::Cell;
use serde::{Deserialize, Serialize};

use crate::error::{CellxError, Result};
use crate::refs::{self, LAST_COL, LAST_ROW};
use crate::value::Scalar;
use crate::workbook::{CellRange, RecalcStats, Workbook};

/// Largest result block, counting its empty cells.
const MAX_RESULT: usize = 20_000_000;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ConsolidateFunction {
    Sum,
    /// 개수: cells that are not empty (COUNTA).
    Count,
    Average,
    Max,
    Min,
    Product,
    /// 숫자 개수 (COUNT).
    CountNumbers,
    /// 표본 표준 편차 (STDEV.S).
    StdDevSample,
    /// 표준 편차 of the whole population (STDEV.P).
    StdDev,
    /// 표본 분산 (VAR.S).
    VarSample,
    /// 분산 of the whole population (VAR.P).
    Var,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ConsolidateOptions {
    /// `Sheet1!$A$1:$C$9`, or a defined name. Without a sheet: the destination's.
    pub sources: Vec<String>,
    pub function: ConsolidateFunction,
    /// 사용할 레이블 → 첫 행 / 왼쪽 열.
    #[serde(default)]
    pub top_row: bool,
    #[serde(default)]
    pub left_column: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct ConsolidateResult {
    pub range: CellRange,
    /// Cells of the result block that held something before.
    pub overwritten: usize,
    /// Source values left out because their row or column has no label.
    pub unlabeled: usize,
    pub stats: RecalcStats,
}

fn calc(message: impl Into<String>) -> CellxError {
    CellxError::Calc(message.into())
}

type Place = (u32, i32, i32);

/// Everything the functions need, one value at a time (Welford's method for the variance).
#[derive(Default)]
struct Acc {
    filled: usize,
    numbers: usize,
    sum: f64,
    mean: f64,
    m2: f64,
    product: f64,
    min: f64,
    max: f64,
    error: Option<String>,
    /// The first number's cell: the result takes its number format.
    first: Option<Place>,
}

impl Acc {
    fn add(&mut self, v: Scalar, at: Place) {
        self.filled += 1;
        match v {
            Scalar::Number(n) => {
                if self.numbers == 0 {
                    (self.product, self.min, self.max, self.first) = (1.0, n, n, Some(at));
                }
                self.numbers += 1;
                self.sum += n;
                self.product *= n;
                self.min = self.min.min(n);
                self.max = self.max.max(n);
                let d = n - self.mean;
                self.mean += d / self.numbers as f64;
                self.m2 += d * (n - self.mean);
            }
            Scalar::Error(e) => {
                self.error.get_or_insert(e);
            }
            _ => {}
        }
    }

    /// `Empty` where there is nothing to work with.
    fn result(&self, f: ConsolidateFunction) -> Scalar {
        use ConsolidateFunction as F;
        match f {
            F::Count => return Scalar::Number(self.filled as f64),
            F::CountNumbers if self.numbers > 0 => return Scalar::Number(self.numbers as f64),
            F::CountNumbers => return Scalar::Empty,
            _ => {}
        }
        if let Some(e) = &self.error {
            return Scalar::Error(e.clone());
        }
        if self.numbers == 0 {
            return Scalar::Empty;
        }
        let n = self.numbers as f64;
        let sample = matches!(f, F::StdDevSample | F::VarSample);
        if sample && self.numbers < 2 {
            return Scalar::Error("#DIV/0!".into());
        }
        let variance = self.m2 / if sample { n - 1.0 } else { n };
        let v = match f {
            F::Sum => self.sum,
            F::Average => self.sum / n,
            F::Max => self.max,
            F::Min => self.min,
            F::Product => self.product,
            F::StdDev | F::StdDevSample => variance.sqrt(),
            _ => variance,
        };
        if v.is_finite() { Scalar::Number(v) } else { Scalar::Error("#NUM!".into()) }
    }
}

/// Labels in the order they first appear, matched without regard to case.
#[derive(Default)]
struct Labels {
    index: HashMap<String, usize>,
    list: Vec<(Scalar, Place)>,
}

impl Labels {
    fn place(&mut self, v: Scalar, at: Place) -> Option<usize> {
        let key = match &v {
            Scalar::Empty => return None,
            Scalar::Text(t) if t.is_empty() => return None,
            Scalar::Text(t) => format!("t{}", t.to_lowercase()),
            Scalar::Number(n) => format!("n{}", n + 0.0),
            Scalar::Bool(b) => format!("b{b}"),
            Scalar::Error(e) => format!("e{e}"),
        };
        let next = self.list.len();
        let i = *self.index.entry(key).or_insert(next);
        if i == next {
            self.list.push((v, at));
        }
        Some(i)
    }
}

/// Text as typed input that stays text: `007`, `1-2` and `=x` need the apostrophe.
pub(crate) fn text_input(t: &str) -> String {
    let plain = t.chars().next().is_some_and(char::is_alphabetic)
        && !t.chars().any(|c| c.is_ascii_digit())
        && t.parse::<f64>().is_err()
        && !t.eq_ignore_ascii_case("true")
        && !t.eq_ignore_ascii_case("false");
    if plain { t.to_string() } else { format!("'{t}") }
}

impl Workbook {
    /// A reference typed in the dialog, on the sheet it names (else `sheet`), or a defined name.
    pub fn consolidate_source(&self, sheet: u32, text: &str) -> Result<(u32, CellRange)> {
        let wrong = || calc(format!("참조가 올바르지 않습니다: {text}"));
        let t = text.trim().trim_start_matches('=').trim();
        let name = self
            .names()
            .into_iter()
            .filter(|n| n.name.eq_ignore_ascii_case(t) && n.scope.is_none_or(|s| s == sheet))
            .max_by_key(|n| n.scope.is_some());
        let formula = match &name {
            Some(n) => format!("={}", n.formula.trim().trim_start_matches('=')),
            None => format!("={t}"),
        };
        let spans = refs::ref_spans(&formula);
        let [s] = spans.as_slice() else { return Err(wrong()) };
        if s.start != 1 || s.end != formula.len() {
            return Err(wrong());
        }
        let at = match &s.sheet {
            None => sheet,
            Some(n) => self
                .sheet_names()
                .iter()
                .position(|x| x.to_lowercase() == n.to_lowercase())
                .ok_or_else(|| calc(format!("시트를 찾을 수 없습니다: {n}")))? as u32,
        };
        Ok((at, CellRange { r0: s.r0, c0: s.c0, r1: s.r1, c1: s.c1 }))
    }

    /// 통합: writes the result with its top left cell at (`row`, `col`). One undo step.
    pub fn consolidate(&mut self, sheet: u32, row: i32, col: i32, o: &ConsolidateOptions) -> Result<ConsolidateResult> {
        let sources = o.sources.iter().filter(|s| !s.trim().is_empty()).map(|s| self.consolidate_source(sheet, s)).collect::<Result<Vec<_>>>()?;
        if sources.is_empty() {
            return Err(calc("통합할 참조 영역을 하나 이상 추가하세요."));
        }
        let (top, left) = (i32::from(o.top_row), i32::from(o.left_column));
        let (mut rows, mut cols) = (Labels::default(), Labels::default());
        let (mut height, mut width) = (0, 0);
        let mut cells: HashMap<(usize, usize), Acc> = HashMap::new();
        let mut unlabeled = 0;
        for (s, r) in &sources {
            let data = &self.model().workbook.worksheet(*s)?.sheet_data;
            // Only rows and cells that exist: a source can be whole columns.
            let used: Vec<i32> = data.rows().into_iter().filter(|x| (r.r0..=r.r1).contains(x)).collect();
            let columns = |x: i32| data.columns_in_row(x).into_iter().filter(|c| (r.c0..=r.c1).contains(c));
            let mut col_at: HashMap<i32, usize> = HashMap::new();
            if o.top_row {
                for c in columns(r.r0).filter(|c| *c >= r.c0 + left) {
                    if let Some(i) = cols.place(self.value(*s, r.r0, c)?, (*s, r.r0, c)) {
                        col_at.insert(c, i);
                    }
                }
            }
            for x in used.into_iter().filter(|x| *x >= r.r0 + top) {
                let row_at = if o.left_column { rows.place(self.value(*s, x, r.c0)?, (*s, x, r.c0)) } else { Some((x - r.r0 - top) as usize) };
                for c in columns(x).filter(|c| *c >= r.c0 + left) {
                    let v = self.value(*s, x, c)?;
                    if matches!(v, Scalar::Empty) {
                        continue;
                    }
                    let col_at = if o.top_row { col_at.get(&c).copied() } else { Some((c - r.c0 - left) as usize) };
                    let (Some(i), Some(j)) = (row_at, col_at) else {
                        unlabeled += 1;
                        continue;
                    };
                    (height, width) = (height.max(i + 1), width.max(j + 1));
                    cells.entry((i, j)).or_default().add(v, (*s, x, c));
                }
            }
        }
        // Labels without any value keep their row or column.
        let (height, width) = (height.max(rows.list.len()) + top as usize, width.max(cols.list.len()) + left as usize);
        if cells.is_empty() {
            return Err(calc(if unlabeled > 0 { "레이블이 있는 데이터를 찾지 못했습니다. 첫 행이나 왼쪽 열에 레이블이 있는지 확인하세요." } else { "통합할 데이터가 없습니다." }));
        }
        if row as usize + height - 1 > LAST_ROW as usize || col as usize + width - 1 > LAST_COL as usize {
            return Err(calc("통합 결과가 시트를 벗어납니다. 대상 위치를 위쪽이나 왼쪽으로 옮기세요."));
        }
        if height * width > MAX_RESULT {
            return Err(calc("통합 결과가 너무 큽니다. 참조 영역을 줄이세요."));
        }
        let range = CellRange { r0: row, c0: col, r1: row + height as i32 - 1, c1: col + width as i32 - 1 };
        if sources.iter().any(|(s, r)| *s == sheet && r.intersects(&range)) {
            return Err(calc("원본 참조 영역이 대상 영역과 겹칩니다. 다른 위치를 선택하세요."));
        }
        let overwritten = self.check_overwrite(sheet, range)?;

        // What goes where: labels, then results.
        let mut out: Vec<(i32, i32, Scalar, Option<Place>)> = Vec::with_capacity(cells.len() + rows.list.len() + cols.list.len());
        for (j, (v, at)) in cols.list.into_iter().enumerate() {
            out.push((row, col + left + j as i32, v, Some(at)));
        }
        for (i, (v, at)) in rows.list.into_iter().enumerate() {
            out.push((row + top + i as i32, col, v, Some(at)));
        }
        use ConsolidateFunction as F;
        let same_unit = !matches!(o.function, F::Count | F::CountNumbers | F::Product | F::Var | F::VarSample);
        let mut results: Vec<_> = cells.into_iter().collect();
        results.sort_unstable_by_key(|(at, _)| *at);
        for ((i, j), acc) in results {
            let v = acc.result(o.function);
            if !matches!(v, Scalar::Empty) {
                out.push((row + top + i as i32, col + left + j as i32, v, acc.first.filter(|_| same_unit)));
            }
        }

        let start = self.begin();
        if let Err(e) = self.write_consolidated(sheet, range, out) {
            self.roll_back(start);
            return Err(e);
        }
        Ok(ConsolidateResult { range, overwritten, unlabeled, stats: self.commit(start)? })
    }

    fn write_consolidated(&mut self, sheet: u32, range: CellRange, out: Vec<(i32, i32, Scalar, Option<Place>)>) -> Result<()> {
        self.clear_for_overwrite(sheet, range)?;
        // (destination style, source style) → the destination's with the source's number format.
        let mut styles: HashMap<(i32, i32), i32> = HashMap::new();
        let mut cells = Vec::with_capacity(out.len());
        for (row, col, v, from) in out {
            let cell = match v {
                Scalar::Empty => continue,
                Scalar::Text(t) => {
                    self.write_input(sheet, row, col, &text_input(&t), true)?;
                    continue;
                }
                Scalar::Error(e) => {
                    self.write_input(sheet, row, col, &e, true)?;
                    continue;
                }
                Scalar::Number(v) => {
                    let mut s = self.model().get_cell_style_index(sheet, row, col)?;
                    if let Some((fs, fr, fc)) = from {
                        let source = self.model().get_cell_style_index(fs, fr, fc)?;
                        s = match styles.get(&(s, source)) {
                            Some(i) => *i,
                            None => {
                                let i = self.with_number_format(s, source)?;
                                styles.insert((s, source), i);
                                i
                            }
                        };
                    }
                    Cell::NumberCell { v, s }
                }
                Scalar::Bool(v) => Cell::BooleanCell { v, s: self.model().get_cell_style_index(sheet, row, col)? },
            };
            cells.push((row, col, Some(cell)));
        }
        if !cells.is_empty() {
            self.um.set_cells(sheet, cells)?;
        }
        Ok(())
    }

    /// Style `s` with the number format of style `source`, unless `s` has a format already.
    fn with_number_format(&mut self, s: i32, source: i32) -> Result<i32> {
        let styles = &mut self.model_mut().workbook.styles;
        let mut style = styles.get_style(s)?;
        let format = styles.get_style(source)?.num_fmt;
        if !style.num_fmt.eq_ignore_ascii_case("general") || format.eq_ignore_ascii_case("general") {
            return Ok(s);
        }
        style.num_fmt = format;
        Ok(match styles.get_style_index(&style) {
            Some(i) => i,
            None => styles.create_new_style(&style),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(wb: &mut Workbook, sheet: u32, rows: &[&[&str]]) {
        let mut cells = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            for (j, v) in r.iter().enumerate().filter(|(_, v)| !v.is_empty()) {
                cells.push((i as i32 + 1, j as i32 + 1, v.to_string()));
            }
        }
        wb.set_inputs(sheet, &cells).unwrap();
    }

    /// Two branches on their own sheets, with different rows and columns, and an empty third sheet.
    fn branches() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        wb.add_sheet().unwrap();
        wb.add_sheet().unwrap();
        wb.rename_sheet(1, "2 지점").unwrap();
        put(&mut wb, 0, &[&["", "1월", "2월"], &["사과", "10", "20"], &["배", "5", ""]]);
        put(&mut wb, 1, &[&["", "2월", "3월"], &["감", "7", "8"], &["사과", "1", "=1+1"]]);
        wb
    }

    fn options(sources: &[&str], function: ConsolidateFunction, top_row: bool, left_column: bool) -> ConsolidateOptions {
        ConsolidateOptions { sources: sources.iter().map(|s| s.to_string()).collect(), function, top_row, left_column }
    }

    fn grid(wb: &Workbook, sheet: u32, r: CellRange) -> Vec<Vec<String>> {
        (r.r0..=r.r1).map(|row| (r.c0..=r.c1).map(|c| wb.value(sheet, row, c).unwrap().display()).collect()).collect()
    }

    #[test]
    fn labels_line_up_rows_and_columns_of_different_sheets() {
        let mut wb = branches();
        let first = wb.sheet_names()[0].clone();
        let sources = [format!("{first}!$A$1:$C$3"), "'2 지점'!A:C".to_string()];
        let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
        let r = wb.consolidate(2, 2, 2, &options(&sources, ConsolidateFunction::Sum, true, true)).unwrap();
        assert_eq!(r.range, CellRange { r0: 2, c0: 2, r1: 5, c1: 5 });
        assert_eq!(
            grid(&wb, 2, r.range),
            [["", "1월", "2월", "3월"], ["사과", "10", "21", "2"], ["배", "5", "", ""], ["감", "", "7", "8"]]
        );
        wb.undo().unwrap();
        assert_eq!((wb.input(2, 3, 3).unwrap(), wb.input(2, 2, 3).unwrap()), (String::new(), String::new()));
    }

    #[test]
    fn one_label_side_and_positions() {
        let mut wb = branches();
        let sources = ["A2:C3", "'2 지점'!A2:C3"];
        let r = wb.consolidate(0, 10, 1, &options(&sources, ConsolidateFunction::Sum, false, true)).unwrap();
        assert_eq!(grid(&wb, 0, r.range), [["사과", "11", "22"], ["배", "5", ""], ["감", "7", "8"]]);
        let sources = ["B1:C3", "'2 지점'!B1:C3"];
        let r = wb.consolidate(0, 10, 6, &options(&sources, ConsolidateFunction::Sum, true, false)).unwrap();
        assert_eq!(grid(&wb, 0, r.range), [["1월", "2월", "3월"], ["10", "27", "8"], ["5", "1", "2"]]);
        // By position, text is left out of a sum but counted by 개수.
        let first = format!("{}!A1:C3", wb.sheet_names()[0]);
        let sources = [first.as_str(), "'2 지점'!A1:C3"];
        let r = wb.consolidate(2, 1, 1, &options(&sources, ConsolidateFunction::Sum, false, false)).unwrap();
        assert_eq!(grid(&wb, 2, r.range), [["", "", ""], ["", "17", "28"], ["", "6", "2"]]);
        let r = wb.consolidate(2, 1, 1, &options(&sources, ConsolidateFunction::Count, false, false)).unwrap();
        assert_eq!(r.overwritten, 4);
        assert_eq!(grid(&wb, 2, r.range), [["", "2", "2"], ["2", "2", "2"], ["2", "2", "1"]]);
    }

    #[test]
    fn every_function() {
        use ConsolidateFunction as F;
        let mut wb = Workbook::new().unwrap();
        put(&mut wb, 0, &[&["2", "4", "9"]]);
        let mut run = |f, sources: &[&str]| {
            wb.consolidate(0, 5, 1, &options(sources, f, false, false)).unwrap();
            wb.value(0, 5, 1).unwrap()
        };
        let all = ["A1", "B1", "C1"];
        for (f, want) in [
            (F::Sum, 15.0), (F::Count, 3.0), (F::Average, 5.0), (F::Max, 9.0), (F::Min, 2.0), (F::Product, 72.0),
            (F::CountNumbers, 3.0), (F::VarSample, 13.0), (F::Var, 26.0 / 3.0), (F::StdDevSample, 13f64.sqrt()), (F::StdDev, (26f64 / 3.0).sqrt()),
        ] {
            let Scalar::Number(got) = run(f, &all) else { panic!("{f:?}") };
            assert!((got - want).abs() < 1e-9, "{f:?}: {got}");
        }
        assert_eq!(run(F::VarSample, &["A1"]), Scalar::Error("#DIV/0!".into()));
        assert_eq!(run(F::Var, &["A1"]), Scalar::Number(0.0));
    }

    #[test]
    fn labels_keep_their_kind_and_unlabeled_values_are_reported() {
        let mut wb = Workbook::new().unwrap();
        put(&mut wb, 0, &[&["'007", "1"], &["abc", "2"], &["ABC", "3"], &["", "4"], &["2026-01-31", "5"], &["x", "=1/0"]]);
        let first = wb.sheet_names()[0].clone();
        wb.add_name("원본", None, &format!("{first}!$A$1:$B$6")).unwrap();
        let r = wb.consolidate(0, 1, 4, &options(&["원본"], ConsolidateFunction::Sum, false, true)).unwrap();
        assert_eq!(r.unlabeled, 1);
        assert_eq!(wb.value(0, 1, 4).unwrap(), Scalar::Text("007".into()));
        assert_eq!((wb.value(0, 2, 4).unwrap(), wb.value(0, 2, 5).unwrap()), (Scalar::Text("abc".into()), Scalar::Number(5.0)));
        assert_eq!(wb.detail(0, 3, 4).unwrap().text, wb.detail(0, 5, 1).unwrap().text);
        assert_eq!(wb.value(0, 4, 5).unwrap(), Scalar::Error("#DIV/0!".into()));
    }

    #[test]
    fn refuses_overlaps_protection_and_bad_references() {
        let mut wb = branches();
        let sum = |s: &[&str]| options(s, ConsolidateFunction::Sum, true, true);
        assert!(wb.consolidate(0, 3, 3, &sum(&["A1:C3"])).is_err());
        for bad in ["", "A1:C3 x", "없는시트!A1:B2", "SUM(A1:B2)", "A1:B2,C1:D2"] {
            assert!(wb.consolidate(0, 10, 1, &sum(&[bad])).is_err(), "{bad}");
        }
        assert!(wb.consolidate(0, LAST_ROW, 1, &sum(&["A1:C3"])).is_err());
        wb.protect_sheet(2, None, Default::default()).unwrap();
        assert!(wb.consolidate(2, 1, 1, &sum(&["'2 지점'!A1:C3"])).is_err());
        assert_eq!(wb.input(2, 1, 2).unwrap(), "");
    }

    #[test]
    fn undo_brings_back_what_was_overwritten() {
        let mut wb = branches();
        wb.set_inputs(0, &[(11, 2, "=B2*2".into()), (10, 1, "메모".into()), (20, 1, "=B11".into())]).unwrap();
        let r = wb.consolidate(0, 10, 1, &options(&["A1:C3"], ConsolidateFunction::Average, true, true)).unwrap();
        assert_eq!(r.overwritten, 2);
        assert_eq!((wb.input(0, 10, 1).unwrap(), wb.value(0, 20, 1).unwrap()), (String::new(), Scalar::Number(10.0)));
        wb.undo().unwrap();
        assert_eq!((wb.input(0, 10, 1).unwrap(), wb.input(0, 11, 2).unwrap()), ("메모".into(), "=B2*2".into()));
        assert_eq!(wb.value(0, 20, 1).unwrap(), Scalar::Number(20.0));
    }
}
