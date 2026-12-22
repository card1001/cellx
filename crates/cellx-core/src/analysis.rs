//! 데이터 → 데이터 분석 (Excel's Analysis ToolPak). The tools read numbers
//! from the sheet and write their tables as constant values.

mod math;
mod tools;

use ironcalc_base::types::Cell;
use serde::{Deserialize, Serialize};

use crate::consolidate::text_input;
use crate::error::{CellxError, Result};
use crate::refs::{self, LAST_COL, LAST_ROW};
use crate::value::Scalar;
use crate::workbook::{CellRange, RecalcStats, Workbook};

/// Most input cells a tool reads, and most cells it writes.
const MAX_CELLS: usize = 5_000_000;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AnalysisTool {
    /// 기술 통계법. `confidence` is in percent.
    Descriptive {
        #[serde(default)]
        summary: bool,
        #[serde(default)]
        confidence: Option<f64>,
        #[serde(default)]
        largest: Option<u32>,
        #[serde(default)]
        smallest: Option<u32>,
    },
    /// 회귀 분석: input is Y, input2 the X columns.
    Regression {
        #[serde(default)]
        constant_zero: bool,
        confidence: f64,
        #[serde(default)]
        residuals: bool,
        #[serde(default)]
        standardized: bool,
    },
    AnovaSingle { alpha: f64 },
    /// 반복 없는 이원 배치법.
    AnovaTwo { alpha: f64 },
    /// 반복 있는 이원 배치법. The input includes the label row and column.
    AnovaReplicated { alpha: f64, rows_per_sample: u32 },
    TPaired {
        alpha: f64,
        #[serde(default)]
        difference: f64,
    },
    TEqual {
        alpha: f64,
        #[serde(default)]
        difference: f64,
    },
    TUnequal {
        alpha: f64,
        #[serde(default)]
        difference: f64,
    },
    FTest { alpha: f64 },
    ZTest {
        alpha: f64,
        #[serde(default)]
        difference: f64,
        variance1: f64,
        variance2: f64,
    },
    Correlation,
    Covariance,
    MovingAverage {
        interval: u32,
        #[serde(default)]
        standard_errors: bool,
    },
    ExpSmoothing {
        damping: f64,
        #[serde(default)]
        standard_errors: bool,
    },
    RankPercentile,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AnalysisOptions {
    pub tool: AnalysisTool,
    /// `A1:C10`, `Sheet2!$A$1:$C$10` or a defined name.
    pub input: String,
    /// The second variable's range, or the X range of a regression.
    #[serde(default)]
    pub input2: String,
    /// 데이터 방향: each row, not each column, is a variable.
    #[serde(default)]
    pub by_rows: bool,
    /// 첫 행(열)에 이름표 사용.
    #[serde(default)]
    pub labels: bool,
    /// Top left cell of the result; a new sheet when `None`.
    #[serde(default)]
    pub output: Option<String>,
    /// Write over cells that hold something.
    #[serde(default)]
    pub overwrite: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct AnalysisResult {
    /// False when the result would cover `overwritten` cells and
    /// `overwrite` was not given: nothing changed.
    pub written: bool,
    pub overwritten: usize,
    pub sheet: u32,
    pub range: CellRange,
    pub stats: Option<RecalcStats>,
}

fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(CellxError::Calc(message.into()))
}

/// One cell of a result table.
#[derive(Clone, Debug, PartialEq)]
enum Out {
    Text(String),
    Num(f64),
    Error(&'static str),
}

/// A result table: cells by 0-based offset, and the styles of some of them.
#[derive(Default, Debug)]
struct Table {
    cells: Vec<(i32, i32, Out)>,
    /// Header cells, shown in italics: (row, first column, last column).
    italic: Vec<(i32, i32, i32)>,
    /// Number formats: (first row, last row, column, format).
    formats: Vec<(i32, i32, i32, &'static str)>,
}

/// One variable of the input: its name and its cells, `None` when empty.
struct Variable {
    name: String,
    values: Vec<Option<f64>>,
    /// Where each value came from, for messages.
    first: (i32, i32),
    step: (i32, i32),
    sheet: String,
}

impl Variable {
    fn cell_name(&self, i: usize) -> String {
        let (r, c) = (self.first.0 + self.step.0 * i as i32, self.first.1 + self.step.1 * i as i32);
        format!("{}{}{r}", self.sheet, refs::column_name(c))
    }

    /// The numbers, leaving empty cells out.
    fn numbers(&self) -> Result<Vec<f64>> {
        let v: Vec<f64> = self.values.iter().flatten().copied().collect();
        if v.is_empty() {
            return fail(format!("'{}'에 숫자가 없습니다", self.name));
        }
        Ok(v)
    }

    /// The numbers, when an empty cell would break the pairing or the order.
    fn all_numbers(&self) -> Result<Vec<f64>> {
        self.values
            .iter()
            .enumerate()
            .map(|(i, v)| v.map_or_else(|| fail(format!("입력 범위에 빈 셀이 있습니다: {}", self.cell_name(i))), Ok))
            .collect()
    }
}

/// A rectangle of the input on its sheet.
#[derive(Clone, Copy)]
struct Input {
    sheet: u32,
    range: CellRange,
}

impl Workbook {
    fn analysis_range(&self, sheet: u32, text: &str, what: &str) -> Result<Input> {
        if text.trim().is_empty() {
            return fail(format!("{what}를 입력하세요"));
        }
        let (at, mut r) = self.consolidate_source(sheet, text)?;
        // Whole columns or rows end at the last cell that holds something.
        if r.r1 == LAST_ROW || r.c1 == LAST_COL {
            let data = &self.model().workbook.worksheet(at)?.sheet_data;
            let (mut last_row, mut last_col) = (0, 0);
            for row in data.rows().into_iter().filter(|x| (r.r0..=r.r1).contains(x)) {
                for c in data.columns_in_row(row).into_iter().filter(|c| (r.c0..=r.c1).contains(c)) {
                    if !matches!(self.value(at, row, c)?, Scalar::Empty) {
                        last_row = last_row.max(row);
                        last_col = last_col.max(c);
                    }
                }
            }
            if last_row == 0 {
                return fail(format!("{what}에 데이터가 없습니다"));
            }
            if r.r1 == LAST_ROW {
                r.r1 = last_row;
            }
            if r.c1 == LAST_COL {
                r.c1 = last_col;
            }
        }
        let cells = (r.r1 - r.r0 + 1) as usize * (r.c1 - r.c0 + 1) as usize;
        if cells > MAX_CELLS {
            return fail(format!("{what}가 너무 큽니다 (셀 {MAX_CELLS}개까지)"));
        }
        Ok(Input { sheet: at, range: r })
    }

    fn analysis_sheet_prefix(&self, at: u32, base: u32) -> String {
        if at == base {
            return String::new();
        }
        format!("{}!", self.sheet_names().get(at as usize).cloned().unwrap_or_default())
    }

    fn analysis_label(&self, sheet: u32, row: i32, col: i32) -> Result<Option<String>> {
        Ok(match self.value(sheet, row, col)? {
            Scalar::Empty => None,
            // As shown, so that a date label reads as a date.
            _ => Some(self.model().get_formatted_cell_value(sheet, row, col)?),
        })
    }

    fn analysis_number(&self, sheet: u32, row: i32, col: i32, prefix: &str) -> Result<Option<f64>> {
        match self.value(sheet, row, col)? {
            Scalar::Empty => Ok(None),
            Scalar::Number(v) => Ok(Some(v)),
            _ => fail(format!("입력 범위에 숫자가 아닌 데이터가 있습니다: {prefix}{}{row}", refs::column_name(col))),
        }
    }

    /// The variables of `input`: its columns, or its rows.
    fn analysis_variables(&self, base: u32, input: Input, by_rows: bool, labels: bool, unnamed: &dyn Fn(usize) -> String) -> Result<Vec<Variable>> {
        let Input { sheet, range: r } = input;
        let (count, length) = if by_rows { (r.r1 - r.r0 + 1, r.c1 - r.c0 + 1) } else { (r.c1 - r.c0 + 1, r.r1 - r.r0 + 1) };
        let skip = i32::from(labels);
        if length <= skip {
            return fail("입력 범위에 데이터가 없습니다");
        }
        if count > 1000 {
            return fail("변수는 1000개까지 분석할 수 있습니다");
        }
        let prefix = self.analysis_sheet_prefix(sheet, base);
        (0..count)
            .map(|k| {
                let at = |i: i32| if by_rows { (r.r0 + k, r.c0 + i) } else { (r.r0 + i, r.c0 + k) };
                let name = if labels { self.analysis_label(sheet, at(0).0, at(0).1)? } else { None };
                let values = (skip..length)
                    .map(|i| self.analysis_number(sheet, at(i).0, at(i).1, &prefix))
                    .collect::<Result<Vec<_>>>()?;
                Ok(Variable {
                    name: name.unwrap_or_else(|| unnamed(k as usize)),
                    values,
                    first: at(skip),
                    step: if by_rows { (0, 1) } else { (1, 0) },
                    sheet: prefix.clone(),
                })
            })
            .collect()
    }

    /// A range that must be one row or one column, as one variable.
    fn analysis_line(&self, base: u32, input: Input, labels: bool, name: &str, what: &str) -> Result<Variable> {
        let r = input.range;
        if r.r0 != r.r1 && r.c0 != r.c1 {
            return fail(format!("{what}는 한 열이나 한 행이어야 합니다"));
        }
        let by_rows = r.r0 == r.r1 && r.c0 != r.c1;
        Ok(self.analysis_variables(base, input, by_rows, labels, &|_| name.to_string())?.remove(0))
    }

    fn analysis_table(&self, sheet: u32, o: &AnalysisOptions) -> Result<(Table, Vec<Input>)> {
        use AnalysisTool as T;
        let first = self.analysis_range(sheet, &o.input, "입력 범위")?;
        let numbered = |i: usize| format!("{} {}", if o.by_rows { "행" } else { "열" }, i + 1);
        let variables = || self.analysis_variables(sheet, first, o.by_rows, o.labels, &numbered);
        let mut inputs = vec![first];
        let mut second = |what: &str| -> Result<Input> {
            let i = self.analysis_range(sheet, &o.input2, what)?;
            inputs.push(i);
            Ok(i)
        };
        let mut pair = |names: (&str, &str)| -> Result<(Variable, Variable)> {
            let b = second("변수 2 입력 범위")?;
            Ok((
                self.analysis_line(sheet, first, o.labels, names.0, "변수 1 입력 범위")?,
                self.analysis_line(sheet, b, o.labels, names.1, "변수 2 입력 범위")?,
            ))
        };
        const PAIR: (&str, &str) = ("변수 1", "변수 2");
        let table = match &o.tool {
            T::Descriptive { summary, confidence, largest, smallest } => {
                tools::descriptive(&variables()?, *summary, *confidence, *largest, *smallest)?
            }
            T::Regression { constant_zero, confidence, residuals, standardized } => {
                let x = second("X축 입력 범위")?;
                if first.range.c0 != first.range.c1 {
                    return fail("Y축 입력 범위는 한 열이어야 합니다");
                }
                let y = self.analysis_variables(sheet, first, false, o.labels, &|_| "Y".into())?.remove(0);
                if x.range.c1 - x.range.c0 >= 100 {
                    return fail("X 변수는 100개까지 분석할 수 있습니다");
                }
                let x = self.analysis_variables(sheet, x, false, o.labels, &|i| format!("X {}", i + 1))?;
                tools::regression(&y, &x, *constant_zero, *confidence, *residuals, *standardized)?
            }
            T::AnovaSingle { alpha } => tools::anova_single(&variables()?, *alpha)?,
            T::AnovaTwo { alpha } => {
                let r = first.range;
                // With labels both the first row and the first column are names.
                let skip = i32::from(o.labels);
                if r.r1 - r.r0 < skip + 1 || r.c1 - r.c0 < skip + 1 {
                    return fail("이원 배치법에는 2행 2열 이상의 데이터가 필요합니다");
                }
                let data = Input { sheet: first.sheet, range: CellRange { r0: r.r0 + skip, c0: r.c0 + skip, ..r } };
                let rows = self.analysis_variables(sheet, data, true, false, &|i| format!("행 {}", i + 1))?;
                let mut row_names: Vec<String> = rows.iter().map(|v| v.name.clone()).collect();
                let mut column_names: Vec<String> = (0..=data.range.c1 - data.range.c0).map(|i| format!("열 {}", i + 1)).collect();
                if o.labels {
                    for (i, n) in row_names.iter_mut().enumerate() {
                        if let Some(t) = self.analysis_label(first.sheet, data.range.r0 + i as i32, r.c0)? {
                            *n = t;
                        }
                    }
                    for (i, n) in column_names.iter_mut().enumerate() {
                        if let Some(t) = self.analysis_label(first.sheet, r.r0, data.range.c0 + i as i32)? {
                            *n = t;
                        }
                    }
                }
                let values = rows.iter().map(Variable::all_numbers).collect::<Result<Vec<_>>>()?;
                tools::anova_two(&row_names, &column_names, &values, *alpha)?
            }
            T::AnovaReplicated { alpha, rows_per_sample } => {
                let r = first.range;
                let per = *rows_per_sample as i32;
                if per < 2 {
                    return fail("표본당 행 수는 2 이상이어야 합니다");
                }
                let (rows, cols) = (r.r1 - r.r0, r.c1 - r.c0);
                if rows % per != 0 || rows / per < 2 || cols < 2 {
                    return fail(format!(
                        "입력 범위는 이름표 행과 이름표 열을 포함해야 하고, 데이터 행 수({rows})는 표본당 행 수({per})의 2배 이상인 배수, 데이터 열은 2개 이상이어야 합니다"
                    ));
                }
                let data = Input { sheet: first.sheet, range: CellRange { r0: r.r0 + 1, c0: r.c0 + 1, ..r } };
                let lines = self.analysis_variables(sheet, data, true, false, &|i| format!("행 {}", i + 1))?;
                let values = lines.iter().map(Variable::all_numbers).collect::<Result<Vec<_>>>()?;
                let mut samples = Vec::new();
                for i in 0..rows / per {
                    samples.push(self.analysis_label(first.sheet, data.range.r0 + i * per, r.c0)?.unwrap_or_else(|| format!("표본 {}", i + 1)));
                }
                let mut columns = Vec::new();
                for i in 0..cols {
                    columns.push(self.analysis_label(first.sheet, r.r0, data.range.c0 + i)?.unwrap_or_else(|| format!("열 {}", i + 1)));
                }
                tools::anova_replicated(&samples, &columns, &values, per as usize, *alpha)?
            }
            T::TPaired { alpha, difference } => {
                let (a, b) = pair(PAIR)?;
                tools::t_paired(&a.name, &b.name, &a.all_numbers()?, &b.all_numbers()?, *alpha, *difference)?
            }
            T::TEqual { alpha, difference } | T::TUnequal { alpha, difference } => {
                let (a, b) = pair(PAIR)?;
                let equal = matches!(o.tool, T::TEqual { .. });
                tools::t_two(&a.name, &b.name, &a.numbers()?, &b.numbers()?, equal, *alpha, *difference)?
            }
            T::FTest { alpha } => {
                let (a, b) = pair(PAIR)?;
                tools::f_test(&a.name, &b.name, &a.numbers()?, &b.numbers()?, *alpha)?
            }
            T::ZTest { alpha, difference, variance1, variance2 } => {
                let (a, b) = pair(PAIR)?;
                tools::z_test(&a.name, &b.name, &a.numbers()?, &b.numbers()?, (*variance1, *variance2), *alpha, *difference)?
            }
            T::Correlation => tools::matrix(&variables()?, true)?,
            T::Covariance => tools::matrix(&variables()?, false)?,
            T::MovingAverage { interval, standard_errors } => {
                let v = self.analysis_line(sheet, first, o.labels, "값", "입력 범위")?;
                tools::moving_average(&v.all_numbers()?, *interval as usize, *standard_errors, first.range.r0 == first.range.r1 && first.range.c0 != first.range.c1)?
            }
            T::ExpSmoothing { damping, standard_errors } => {
                let v = self.analysis_line(sheet, first, o.labels, "값", "입력 범위")?;
                tools::exp_smoothing(&v.all_numbers()?, *damping, *standard_errors, first.range.r0 == first.range.r1 && first.range.c0 != first.range.c1)?
            }
            T::RankPercentile => tools::rank_percentile(&variables()?)?,
        };
        Ok((table, inputs))
    }

    /// 데이터 분석 from the sheet `sheet`. One undo step.
    pub fn analyze(&mut self, sheet: u32, o: &AnalysisOptions) -> Result<AnalysisResult> {
        let (table, inputs) = self.analysis_table(sheet, o)?;
        let height = table.cells.iter().map(|c| c.0 + 1).max().unwrap_or(1);
        let width = table.cells.iter().map(|c| c.1 + 1).max().unwrap_or(1);
        if table.cells.len() > MAX_CELLS {
            return fail("결과가 너무 큽니다. 입력 범위를 줄이세요.");
        }
        let target = match o.output.as_deref() {
            None => None,
            Some(text) if text.trim().is_empty() => return fail("출력 범위를 입력하세요"),
            Some(text) => {
                let (at, r) = self.consolidate_source(sheet, text)?;
                Some((at, r.r0, r.c0))
            }
        };
        let (row, col) = target.map_or((1, 1), |t| (t.1, t.2));
        if row + height - 1 > LAST_ROW || col + width - 1 > LAST_COL {
            return fail("결과가 시트를 벗어납니다. 출력 위치를 위쪽이나 왼쪽으로 옮기세요.");
        }
        let range = CellRange { r0: row, c0: col, r1: row + height - 1, c1: col + width - 1 };
        let mut overwritten = 0;
        match target {
            Some((at, ..)) => {
                if inputs.iter().any(|i| i.sheet == at && i.range.intersects(&range)) {
                    return fail("출력 범위가 입력 범위와 겹칩니다. 다른 위치를 선택하세요.");
                }
                overwritten = self.check_overwrite(at, range)?;
                if overwritten > 0 && !o.overwrite {
                    return Ok(AnalysisResult { written: false, overwritten, sheet: at, range, stats: None });
                }
            }
            None => self.book_guard()?,
        }
        let start = self.begin();
        match self.write_analysis(target.map(|t| t.0), range, table) {
            Ok(at) => Ok(AnalysisResult { written: true, overwritten, sheet: at, range, stats: Some(self.commit(start)?) }),
            Err(e) => {
                self.roll_back(start);
                Err(e)
            }
        }
    }

    fn write_analysis(&mut self, sheet: Option<u32>, range: CellRange, table: Table) -> Result<u32> {
        let at = match sheet {
            Some(s) => {
                self.clear_for_overwrite(s, range)?;
                s
            }
            None => {
                self.um.new_sheet()?;
                self.sheet_names().len() as u32 - 1
            }
        };
        let mut cells = Vec::with_capacity(table.cells.len());
        for (r, c, v) in table.cells {
            let (row, col) = (range.r0 + r, range.c0 + c);
            match v {
                Out::Text(t) => self.write_input(at, row, col, &text_input(&t), true)?,
                Out::Error(e) => self.write_input(at, row, col, e, true)?,
                Out::Num(v) if !v.is_finite() => self.write_input(at, row, col, "#NUM!", true)?,
                // `+ 0.0` turns -0 into 0.
                Out::Num(v) => cells.push((row, col, Some(Cell::NumberCell { v: v + 0.0, s: self.model().get_cell_style_index(at, row, col)? }))),
            }
        }
        if !cells.is_empty() {
            self.um.set_cells(at, cells)?;
        }
        let area = |r0: i32, c0: i32, r1: i32, c1: i32| CellRange { r0: range.r0 + r0, c0: range.c0 + c0, r1: range.r0 + r1, c1: range.c0 + c1 }.area(at);
        for (r, c0, c1) in table.italic {
            self.um.update_range_style(&area(r, c0, r, c1), "font.i", "true")?;
        }
        for (r0, r1, c, format) in table.formats {
            self.um.update_range_style(&area(r0, c, r1, c), "num_fmt", format)?;
        }
        if sheet.is_none() {
            self.um.set_columns_width(at, range.c0, range.c1, 120.0)?;
        }
        Ok(at)
    }
}

#[cfg(test)]
mod tests;
