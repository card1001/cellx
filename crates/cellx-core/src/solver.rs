//! 해 찾기 (Solver): finds values of the variable cells that make the
//! objective cell largest, smallest or equal to a value within constraints.
//!
//! The sheet is only a function here: values go in the variable cells, the
//! formulas that depend on them are recalculated, results are read. Like 목표값
//! 찾기 this happens outside the undo history and the cells are put back
//! before returning; [`Workbook::keep_solution`] then writes the answer as one
//! undo step. The search itself is in [`crate::solver_math`].
//!
//! What a result claims is limited to what is known. `Optimal`, `Infeasible`
//! and `Unbounded` come only from the simplex method, for a model whose
//! linearity was measured first and whose answer the sheet confirmed.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::{CellxError, Result};
use crate::job::JobPhase;
use crate::refs::column_name;
use ironcalc_base::CellShift;
use crate::solver_math::{
    random_point, solve_mip, solve_nlp, Control, Halt, Lp, MipEnd, NlpEnd, NlpSpec, Rel, Rng, Row, Sample, Stop, INT_TOL,
};
use crate::value::Scalar;
use crate::workbook::{CellRange, RecalcStats, Workbook};

/// 변수 셀 at most, as in Excel.
const MAX_VARIABLES: usize = 200;
/// Constraints at most, counted per cell.
const MAX_CONSTRAINTS: usize = 1000;
/// Relative precision of constraints (Excel's 제한 조건 정밀도 is 0.000001 as well).
const PRECISION: f64 = 1e-6;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SolverGoal {
    #[default]
    Max,
    Min,
    /// 지정값
    Value,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SolverMethod {
    /// 단순 LP
    Lp,
    /// 비선형 (local)
    #[default]
    Nonlinear,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SolverOp {
    Le,
    Eq,
    Ge,
    Int,
    Bin,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SolverConstraint {
    /// A cell or range.
    pub left: String,
    pub op: SolverOp,
    /// A number, a cell, or a range as large as `left`. Unused for int and bin.
    #[serde(default)]
    pub right: String,
}

/// The model of a sheet as the dialog shows it: addresses are text, so an
/// unfinished model can be kept too.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct SolverModel {
    pub sheet: u32,
    /// 목표 셀. Empty: any solution of the constraints will do.
    pub objective: String,
    pub goal: SolverGoal,
    pub target: f64,
    pub variables: String,
    pub constraints: Vec<SolverConstraint>,
    /// 제한되지 않는 변수를 음이 아닌 수로 설정
    pub non_negative: bool,
    pub method: SolverMethod,
    /// Extra random starting points for the nonlinear method.
    pub multistart: bool,
    pub max_seconds: u32,
    pub max_iterations: u32,
}

impl Default for SolverModel {
    fn default() -> Self {
        SolverModel {
            sheet: 0,
            objective: String::new(),
            goal: SolverGoal::Max,
            target: 0.0,
            variables: String::new(),
            constraints: Vec::new(),
            non_negative: true,
            method: SolverMethod::Nonlinear,
            multistart: false,
            max_seconds: 60,
            max_iterations: 1_000_000,
        }
    }
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SolverStatus {
    /// Proven optimal, for the linear model.
    Optimal,
    /// The constraints are met, and the 지정값 if one was asked for.
    Satisfied,
    /// Nothing better nearby; there may be farther away.
    Local,
    /// The best found, without the search having settled.
    Stalled,
    /// Proven: no values meet the constraints (linear model).
    Infeasible,
    /// None were found, which is no proof (nonlinear method).
    NotFound,
    /// Proven: the objective has no limit (linear model).
    Unbounded,
    /// The objective grew without a limit in sight (nonlinear method).
    Diverges,
    /// 단순 LP was asked for, but `cell` is not linear in the variables.
    NotLinear,
    /// `cell` is an error or text for the values tried.
    CellError,
    TimeLimit,
    IterationLimit,
    /// Rounding errors: no reliable answer.
    Numerical,
    /// The model goes through data sheet formulas or data tables, which are
    /// not recalculated while solving.
    NotRecalculated,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SolvedCell {
    pub row: i32,
    pub col: i32,
    pub before: Option<f64>,
    pub value: f64,
}

#[derive(Serialize, Clone, Debug)]
pub struct SolverResult {
    pub status: SolverStatus,
    pub cell: Option<String>,
    /// Values that meet every constraint, to keep or not; empty if there are none.
    pub values: Vec<SolvedCell>,
    pub objective_before: Option<f64>,
    pub objective: Option<f64>,
    pub iterations: u64,
    pub elapsed_ms: u64,
}

type Cell = (i32, i32);

#[derive(Clone, Copy, Debug)]
enum Side {
    Number(f64),
    Cell(Cell),
}

struct Problem {
    objective: Option<Cell>,
    goal: SolverGoal,
    target: f64,
    vars: Vec<Cell>,
    rows: Vec<(Cell, Rel, Side)>,
    ints: Vec<bool>,
    lb: Vec<f64>,
    ub: Vec<f64>,
}

impl Problem {
    /// Cells whose values matter: the objective, then both sides of each constraint.
    fn outputs(&self) -> Vec<Side> {
        self.objective.map(Side::Cell).into_iter().chain(self.rows.iter().flat_map(|(l, _, r)| [Side::Cell(*l), *r])).collect()
    }
}

fn wrong(text: impl Into<String>) -> CellxError {
    CellxError::Calc(text.into())
}

fn name(c: Cell) -> String {
    format!("${}${}", column_name(c.1), c.0)
}

/// `$B$2` → (2, 2).
fn corner(text: &str) -> Option<Cell> {
    let t = text.trim().replace('$', "").to_ascii_uppercase();
    let at = t.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = t.split_at(at);
    if letters.is_empty() || letters.len() > 3 || digits.len() > 7 || !letters.chars().all(|c| c.is_ascii_uppercase()) || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let col = letters.bytes().fold(0, |n, b| n * 26 + (b - b'A') as i32 + 1);
    let row: i32 = digits.parse().ok()?;
    ((1..=1_048_576).contains(&row) && col <= 16_384).then_some((row, col))
}

fn number(text: &str) -> Option<f64> {
    let t = text.trim().trim_start_matches('=');
    let (t, unit) = match t.strip_suffix('%') {
        Some(t) => (t, 0.01),
        None => (t, 1.0),
    };
    // "inf" and "nan" are numbers to Rust only.
    if !t.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    t.trim().parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| v * unit)
}

/// Rounding noise out of an answer: 12 significant digits.
fn clean(v: f64) -> f64 {
    if v.abs() < 1e-11 {
        return 0.0;
    }
    format!("{v:.11e}").parse().unwrap_or(v)
}

fn tolerance(size: f64) -> f64 {
    PRECISION * size.abs().max(1.0)
}

/// What the search concluded, before the sheet has confirmed it.
struct Outcome {
    status: SolverStatus,
    cell: Option<String>,
    x: Option<Vec<f64>>,
    /// What the linear model says the outputs are at `x`.
    predicted: Option<Vec<f64>>,
}

impl Outcome {
    fn none(status: SolverStatus, cell: Option<String>) -> Self {
        Outcome { status, cell, x: None, predicted: None }
    }
}

fn limit(h: Halt) -> Result<SolverStatus> {
    match h {
        Halt::Time => Ok(SolverStatus::TimeLimit),
        Halt::Iterations => Ok(SolverStatus::IterationLimit),
        Halt::Cancelled => Err(CellxError::Cancelled),
    }
}

/// The sheet as a function of the variable cells.
struct Sheet<'a> {
    wb: &'a mut Workbook,
    sheet: u32,
    vars: &'a [Cell],
    outputs: Vec<Side>,
    now: Vec<Option<f64>>,
}

impl Sheet<'_> {
    /// Puts `x` in the variable cells and recalculates what depends on them.
    fn put(&mut self, x: &[f64]) -> Result<()> {
        let model = self.wb.um.get_model_mut();
        let mut keys = Vec::new();
        for (j, v) in x.iter().enumerate() {
            if self.now[j] != Some(*v) {
                let (r, c) = self.vars[j];
                model.update_cell_with_number(self.sheet, r, c, *v)?;
                self.now[j] = Some(*v);
                keys.push((self.sheet, r, c));
            }
        }
        if !keys.is_empty() {
            model.evaluate_changed(&keys);
        }
        Ok(())
    }

    /// The outputs; NaN for a cell without a number.
    fn read(&self) -> Vec<f64> {
        self.outputs
            .iter()
            .map(|side| match side {
                Side::Number(v) => *v,
                Side::Cell((r, c)) => match self.wb.value(self.sheet, *r, *c) {
                    Ok(Scalar::Number(v)) => v,
                    Ok(Scalar::Empty) => 0.0,
                    Ok(Scalar::Bool(b)) => f64::from(b),
                    _ => f64::NAN,
                },
            })
            .collect()
    }

    fn at(&mut self, x: &[f64]) -> Result<Vec<f64>> {
        self.put(x)?;
        Ok(self.read())
    }

    fn label(&self, k: usize) -> Option<String> {
        match self.outputs.get(k)? {
            Side::Cell(c) => Some(name(*c)),
            Side::Number(_) => None,
        }
    }

    /// The first output that is not a number.
    fn undefined(&self, y: &[f64]) -> Option<String> {
        y.iter().position(|v| !v.is_finite()).and_then(|k| self.label(k))
    }
}

impl Workbook {
    /// The model kept for a sheet, or an empty one.
    pub fn solver_model(&self, sheet: u32) -> SolverModel {
        self.solver_models.iter().find(|m| m.sheet == sheet).cloned().unwrap_or(SolverModel { sheet, ..Default::default() })
    }

    pub fn solver_models(&self) -> &[SolverModel] {
        &self.solver_models
    }

    pub(crate) fn set_solver_models(&mut self, models: Vec<SolverModel>) {
        self.solver_models = models;
    }

    /// Keeps the model with the sheet; an empty one is forgotten.
    pub fn set_solver_model(&mut self, model: SolverModel) -> Result<()> {
        if model.sheet as usize >= self.sheet_names().len() {
            return Err(wrong(format!("시트가 없습니다: {}", model.sheet)));
        }
        let start = self.begin();
        self.solver_models.retain(|m| m.sheet != model.sheet);
        if !(model.objective.trim().is_empty() && model.variables.trim().is_empty() && model.constraints.is_empty()) {
            self.solver_models.push(model);
            self.solver_models.sort_by_key(|m| m.sheet);
        }
        self.commit(start)?;
        Ok(())
    }

    /// Rows or columns were inserted or deleted: addresses follow.
    pub(crate) fn shift_solver_models(&mut self, sheet: u32, shift_by: &CellShift) {
        let own = self.sheet_names().get(sheet as usize).cloned().unwrap_or_default();
        let shift = |text: &mut String| {
            if !text.is_empty() {
                let bare = text.trim_start_matches('=');
                *text = crate::refs::shift_refs(&format!("={bare}"), &own, &own, shift_by).trim_start_matches('=').to_string();
            }
        };
        for m in self.solver_models.iter_mut().filter(|m| m.sheet == sheet) {
            shift(&mut m.objective);
            shift(&mut m.variables);
            for c in &mut m.constraints {
                shift(&mut c.left);
                shift(&mut c.right);
            }
        }
    }

    /// "B2:B4,D5" → its cells, each once.
    fn solver_cells(&self, sheet: u32, text: &str, most: usize) -> Result<Vec<Cell>> {
        let own = self.sheet_names().get(sheet as usize).cloned().unwrap_or_default();
        let mut out: Vec<Cell> = Vec::new();
        for part in text.trim().trim_start_matches('=').split([',', ';']).map(str::trim).filter(|p| !p.is_empty()) {
            let bad = || wrong(format!("셀 주소가 올바르지 않습니다: {part}"));
            let range = match part.rsplit_once('!') {
                None => part,
                Some((s, range)) if s.trim_matches('\'').replace("''", "'").eq_ignore_ascii_case(&own) => range,
                Some((s, _)) if s.starts_with('#') => return Err(bad()),
                Some(_) => return Err(wrong(format!("해 찾기의 셀은 모두 현재 시트에 있어야 합니다: {part}"))),
            };
            let (a, b) = range.split_once(':').unwrap_or((range, range));
            let (a, b) = (corner(a).ok_or_else(bad)?, corner(b).ok_or_else(bad)?);
            let r = CellRange { r0: a.0, c0: a.1, r1: b.0, c1: b.1 }.normalized();
            if (r.r1 - r.r0 + 1) as i64 * (r.c1 - r.c0 + 1) as i64 > most as i64 {
                return Err(wrong(format!("셀이 너무 많습니다: {part} (최대 {most}개)")));
            }
            for row in r.r0..=r.r1 {
                for col in r.c0..=r.c1 {
                    if !out.contains(&(row, col)) {
                        out.push((row, col));
                    }
                }
            }
        }
        if out.len() > most {
            return Err(wrong(format!("셀이 너무 많습니다: {text} (최대 {most}개)")));
        }
        Ok(out)
    }

    fn solver_problem(&self, m: &SolverModel) -> Result<Problem> {
        let sheet = m.sheet;
        let vars = self.solver_cells(sheet, &m.variables, MAX_VARIABLES)?;
        if vars.is_empty() {
            return Err(wrong("변수 셀을 지정하세요"));
        }
        for &(r, c) in &vars {
            self.guard(sheet, CellRange { r0: r, c0: c, r1: r, c1: c }, crate::sheetopts::Guard::Content)?;
            let fixed = self.input(sheet, r, c)?.starts_with('=') || self.data_table_at(sheet, r, c).is_some();
            if fixed || !matches!(self.value(sheet, r, c)?, Scalar::Number(_) | Scalar::Empty) {
                return Err(wrong(format!("변수 셀에는 수식이나 텍스트가 아닌 숫자가 있어야 합니다: {}", name((r, c)))));
            }
        }
        let objective = match self.solver_cells(sheet, &m.objective, 1)?.first() {
            None if m.constraints.is_empty() => return Err(wrong("목표 셀이나 제한 조건을 지정하세요")),
            None => None,
            Some(&(r, c)) if self.input(sheet, r, c)?.starts_with('=') => Some((r, c)),
            Some(_) => return Err(wrong("목표 셀에는 수식이 들어 있어야 합니다")),
        };
        if m.goal == SolverGoal::Value && !m.target.is_finite() {
            return Err(wrong("지정값이 올바르지 않습니다"));
        }
        let n = vars.len();
        let mut p = Problem {
            objective,
            goal: m.goal,
            target: m.target,
            vars,
            rows: Vec::new(),
            ints: vec![false; n],
            lb: vec![f64::NEG_INFINITY; n],
            ub: vec![f64::INFINITY; n],
        };
        // Variables with a lower limit of their own are not made >= 0.
        let mut limited = vec![false; n];
        for c in &m.constraints {
            let left = self.solver_cells(sheet, &c.left, MAX_CONSTRAINTS)?;
            if left.is_empty() {
                return Err(wrong("제한 조건의 셀 참조를 지정하세요"));
            }
            let index = |cell: &Cell| p.vars.iter().position(|v| v == cell);
            if matches!(c.op, SolverOp::Int | SolverOp::Bin) {
                for cell in &left {
                    let j = index(cell).ok_or_else(|| wrong(format!("정수와 이진 조건은 변수 셀에만 쓸 수 있습니다: {}", name(*cell))))?;
                    p.ints[j] = true;
                    if c.op == SolverOp::Bin {
                        p.lb[j] = p.lb[j].max(0.0);
                        p.ub[j] = p.ub[j].min(1.0);
                        limited[j] = true;
                    }
                }
                continue;
            }
            let right: Vec<Side> = match number(&c.right) {
                Some(v) => vec![Side::Number(v)],
                None => self.solver_cells(sheet, &c.right, MAX_CONSTRAINTS)?.into_iter().map(Side::Cell).collect(),
            };
            if right.len() != 1 && right.len() != left.len() {
                return Err(wrong(format!("제한 조건의 오른쪽은 숫자, 셀 하나, 또는 왼쪽과 크기가 같은 범위여야 합니다: {}", c.left)));
            }
            for (i, cell) in left.iter().enumerate() {
                let side = right[if right.len() == 1 { 0 } else { i }];
                if let Some(j) = index(cell) {
                    limited[j] |= c.op != SolverOp::Le;
                    // A limit that cannot change is a bound of the variable.
                    let fixed = match side {
                        Side::Number(v) => Some(v),
                        Side::Cell(at) if index(&at).is_some() || self.input(sheet, at.0, at.1)?.starts_with('=') => None,
                        Side::Cell(at) => match self.value(sheet, at.0, at.1)? {
                            Scalar::Number(v) => Some(v),
                            Scalar::Empty => Some(0.0),
                            _ => None,
                        },
                    };
                    if let Some(v) = fixed {
                        if c.op != SolverOp::Le {
                            p.lb[j] = p.lb[j].max(v);
                        }
                        if c.op != SolverOp::Ge {
                            p.ub[j] = p.ub[j].min(v);
                        }
                        continue;
                    }
                }
                let rel = match c.op {
                    SolverOp::Le => Rel::Le,
                    SolverOp::Ge => Rel::Ge,
                    _ => Rel::Eq,
                };
                p.rows.push((*cell, rel, side));
            }
        }
        if p.rows.len() > MAX_CONSTRAINTS {
            return Err(wrong(format!("제한 조건이 너무 많습니다 (최대 {MAX_CONSTRAINTS}개)")));
        }
        for j in 0..n {
            if m.non_negative && !limited[j] {
                p.lb[j] = 0.0;
            }
            if p.ints[j] {
                p.lb[j] = (p.lb[j] - INT_TOL).ceil();
                p.ub[j] = (p.ub[j] + INT_TOL).floor();
            }
        }
        Ok(p)
    }

    /// 해 찾기 with the model kept for `sheet`. The sheet is left as it was;
    /// [`Self::keep_solution`] writes the values found. Cancelled through the
    /// data store's job monitor, like the other long jobs.
    pub fn solve(&mut self, sheet: u32) -> Result<SolverResult> {
        let model = self.solver_model(sheet);
        let p = self.solver_problem(&model)?;
        let began = Instant::now();
        let monitor = self.data.monitor();
        monitor.begin();
        monitor.set_phase(JobPhase::Converting);
        let mut before = Vec::with_capacity(p.vars.len());
        for &(r, c) in &p.vars {
            before.push(match self.value(sheet, r, c)? {
                Scalar::Number(v) => Some(v),
                _ => None,
            });
        }
        let cancelled = || monitor.is_cancelled();
        let report = |n: u64| monitor.set_rows(n, 0);
        let mut ctl = Control {
            deadline: began + Duration::from_secs(u64::from(model.max_seconds.clamp(1, 3600))),
            max_iterations: u64::from(model.max_iterations.max(1)),
            iterations: 0,
            cancelled: &cancelled,
            report: &report,
        };
        let through_data = !self.bridges.is_empty() || !self.data_tables.is_empty();
        let mut f = Sheet { wb: &mut *self, sheet, vars: &p.vars, outputs: p.outputs(), now: before.clone() };
        let objective_before = p.objective.map(|_| f.read()[0]).filter(|v| v.is_finite());
        let solved = search(&mut f, &p, &model, &before, &mut ctl);
        // Data sheet formulas are not part of the quick recalculation: with
        // any in the workbook, a complete one has to agree with the answer.
        let checked = solved.and_then(|(mut result, x)| {
            if through_data {
                // Without an answer, any other point shows the dependence.
                let x = x.unwrap_or_else(|| {
                    let from = before.iter().map(|v| v.unwrap_or(0.0)).enumerate();
                    from.map(|(j, v)| if v + 1.0 <= p.ub[j] { v + 1.0 } else { v - 1.0 }).collect()
                });
                let quick = f.at(&x)?;
                f.wb.recalc()?;
                let full = f.read();
                if quick.iter().zip(&full).any(|(a, b)| !((a - b).abs() <= tolerance(*a))) {
                    result = Outcome::none(SolverStatus::NotRecalculated, None);
                }
            }
            Ok(result)
        });
        // Back to the original values whatever happened, without history.
        let restored = self.restore_cells(sheet, &p.vars, &before, through_data);
        monitor.end();
        let outcome = checked?;
        restored?;
        let values: Vec<SolvedCell> = match &outcome.x {
            Some(x) => p.vars.iter().zip(x).zip(&before).map(|((&(row, col), value), before)| SolvedCell { row, col, before: *before, value: *value }).collect(),
            None => Vec::new(),
        };
        Ok(SolverResult {
            status: outcome.status,
            cell: outcome.cell,
            values,
            objective_before,
            objective: p.objective.and(outcome.predicted).map(|y| y[0]),
            iterations: ctl.iterations,
            elapsed_ms: began.elapsed().as_millis() as u64,
        })
    }

    fn restore_cells(&mut self, sheet: u32, cells: &[Cell], values: &[Option<f64>], full: bool) -> Result<()> {
        let model = self.um.get_model_mut();
        let mut keys = Vec::new();
        for (&(r, c), v) in cells.iter().zip(values) {
            match v {
                Some(v) => model.update_cell_with_number(sheet, r, c, *v)?,
                None => model.range_clear_contents(&CellRange { r0: r, c0: c, r1: r, c1: c }.area(sheet))?,
            }
            keys.push((sheet, r, c));
        }
        model.evaluate_changed(&keys);
        if full {
            self.recalc()?;
        }
        Ok(())
    }

    /// 해 보존: writes the values found, as one undo step.
    pub fn keep_solution(&mut self, sheet: u32, values: &[(i32, i32, f64)]) -> Result<RecalcStats> {
        let cells: Vec<(i32, i32, String)> = values.iter().map(|(r, c, v)| (*r, *c, format!("{v}"))).collect();
        self.set_inputs(sheet, &cells)
    }
}

/// Solves and has the sheet confirm the answer; also returns the values to
/// check against a complete recalculation.
fn search(f: &mut Sheet, p: &Problem, m: &SolverModel, before: &[Option<f64>], ctl: &mut Control) -> Result<(Outcome, Option<Vec<f64>>)> {
    let n = p.vars.len();
    if (0..n).any(|j| p.lb[j] > p.ub[j] + tolerance(p.ub[j]) * 1e-3) {
        // Limits of a variable that exclude each other, whatever the formulas.
        return Ok((Outcome::none(SolverStatus::Infeasible, None), None));
    }
    let x0: Vec<f64> = (0..n)
        .map(|j| {
            let v = before[j].unwrap_or(0.0);
            (if p.ints[j] { v.round() } else { v }).max(p.lb[j]).min(p.ub[j])
        })
        .collect();
    let mut out = match m.method {
        SolverMethod::Lp => linear(f, p, &x0, ctl)?,
        SolverMethod::Nonlinear => nonlinear(f, p, &x0, m.multistart, ctl)?,
    };
    let Some(x) = out.x.take() else { return Ok((out, None)) };
    // The values as they will be written have to meet the constraints on the sheet.
    let neat: Vec<f64> = (0..n).map(|j| if p.ints[j] { x[j].round() } else { clean(x[j]) }).collect();
    for x in [neat, x] {
        let y = f.at(&x)?;
        if !meets(p, &x, &y) {
            continue;
        }
        if let Some(k) = out.predicted.as_ref().and_then(|q| differs(q, &y)) {
            return Ok((Outcome::none(SolverStatus::NotLinear, f.label(k)), None));
        }
        out.x = Some(x.clone());
        out.predicted = Some(y);
        return Ok((out, Some(x)));
    }
    let y = f.read();
    let (status, cell) = match (f.undefined(&y), out.predicted.as_ref().and_then(|q| differs(q, &y))) {
        (Some(cell), _) => (SolverStatus::CellError, Some(cell)),
        (None, Some(k)) => (SolverStatus::NotLinear, f.label(k)),
        (None, None) => (SolverStatus::Numerical, None),
    };
    Ok((Outcome::none(status, cell), None))
}

/// The first output that is not what the linear model says.
fn differs(predicted: &[f64], y: &[f64]) -> Option<usize> {
    predicted.iter().zip(y).position(|(a, b)| !((a - b).abs() <= tolerance(a.abs().max(b.abs()))))
}

fn meets(p: &Problem, x: &[f64], y: &[f64]) -> bool {
    let bounds = (0..x.len()).all(|j| x[j] >= p.lb[j] - tolerance(p.lb[j]) && x[j] <= p.ub[j] + tolerance(p.ub[j]));
    let first = usize::from(p.objective.is_some());
    let rows = p.rows.iter().enumerate().all(|(i, (_, rel, _))| {
        let (l, r) = (y[first + 2 * i], y[first + 2 * i + 1]);
        let tol = tolerance(r);
        match rel {
            Rel::Le => l - r <= tol,
            Rel::Ge => r - l <= tol,
            Rel::Eq => (l - r).abs() <= tol,
        }
    });
    let goal = p.objective.is_none() || (y[0].is_finite() && (p.goal != SolverGoal::Value || (y[0] - p.target).abs() <= tolerance(p.target)));
    bounds && rows && goal
}

/// Slopes of the outputs, measured; `Err` is the outcome when they are not constant.
struct Slopes {
    /// Per output: one slope per variable, and the value at zero.
    c: Vec<Vec<f64>>,
    d: Vec<f64>,
}

fn measure(f: &mut Sheet, p: &Problem, x0: &[f64], ctl: &mut Control) -> std::result::Result<std::result::Result<Slopes, Outcome>, CellxError> {
    let n = x0.len();
    let y0 = f.at(x0)?;
    if let Some(cell) = f.undefined(&y0) {
        return Ok(Err(Outcome::none(SolverStatus::CellError, Some(cell))));
    }
    let k = y0.len();
    let mut s = Slopes { c: vec![vec![0.0; n]; k], d: y0.clone() };
    let mut points: Vec<Vec<f64>> = Vec::new();
    for j in 0..n {
        if let Err(h) = ctl.check() {
            return Ok(Err(Outcome::none(limit(h)?, None)));
        }
        let (down, up) = (p.lb[j] - x0[j], p.ub[j] - x0[j]);
        let step = x0[j].abs().max(1.0);
        let h = if up >= step {
            step
        } else if -down >= step {
            -step
        } else if up >= -down {
            up
        } else {
            down
        };
        if h == 0.0 {
            // Held at one value: part of the constants.
            continue;
        }
        let mut x = x0.to_vec();
        x[j] += h;
        let y = f.at(&x)?;
        if let Some(cell) = f.undefined(&y) {
            return Ok(Err(Outcome::none(SolverStatus::CellError, Some(cell))));
        }
        for i in 0..k {
            let noise = 1e-14 * (y[i].abs() + y0[i].abs());
            let rise = y[i] - y0[i];
            let slope = if rise.abs() <= noise { 0.0 } else { rise / h };
            // 0.3 rather than 0.29999999999999893, where the noise allows it.
            let round = clean(slope);
            s.c[i][j] = if ((round - slope) * h).abs() <= noise { round } else { slope };
            s.d[i] -= s.c[i][j] * x0[j];
        }
        // Half and twice as far, and the other way.
        for t in [0.5, 2.0, -1.0] {
            let v = x0[j] + t * h;
            if v >= p.lb[j] && v <= p.ub[j] && !(p.ints[j] && v != v.round()) {
                let mut x = x0.to_vec();
                x[j] = v;
                points.push(x);
            }
        }
    }
    let mut rng = Rng::new();
    for reach in [1.0, 10.0, 10.0, 100.0, 1000.0, 1000.0] {
        let mut x = random_point(&mut rng, x0, &p.lb, &p.ub, reach);
        (0..n).filter(|j| p.ints[*j]).for_each(|j| x[j] = x[j].round());
        points.push(x);
    }
    for x in points {
        if let Err(h) = ctl.check() {
            return Ok(Err(Outcome::none(limit(h)?, None)));
        }
        let y = f.at(&x)?;
        for i in 0..k {
            let mut sum = s.d[i];
            let mut size = s.d[i].abs().max(y0[i].abs()).max(1e-6);
            for j in 0..n {
                sum += s.c[i][j] * x[j];
                size = size.max((s.c[i][j] * x[j]).abs());
            }
            if !((y[i] - sum).abs() <= 1e-8 * size) {
                return Ok(Err(Outcome::none(SolverStatus::NotLinear, f.label(i))));
            }
        }
    }
    Ok(Ok(s))
}

fn linear(f: &mut Sheet, p: &Problem, x0: &[f64], ctl: &mut Control) -> Result<Outcome> {
    let s = match measure(f, p, x0, ctl)? {
        Ok(s) => s,
        Err(outcome) => return Ok(outcome),
    };
    let n = x0.len();
    let first = usize::from(p.objective.is_some());
    let mut lp = Lp { c: vec![0.0; n], rows: Vec::new(), lb: p.lb.clone(), ub: p.ub.clone() };
    // A variable held at one value has no measured slope; its bounds fix it.
    for (i, (_, rel, _)) in p.rows.iter().enumerate() {
        let (l, r) = (first + 2 * i, first + 2 * i + 1);
        lp.rows.push(Row { a: (0..n).map(|j| s.c[l][j] - s.c[r][j]).collect(), rel: *rel, b: s.d[r] - s.d[l] });
    }
    let optimising = p.objective.is_some() && p.goal != SolverGoal::Value;
    if p.objective.is_some() {
        match p.goal {
            SolverGoal::Max => lp.c = s.c[0].iter().map(|v| -v).collect(),
            SolverGoal::Min => lp.c = s.c[0].clone(),
            SolverGoal::Value => lp.rows.push(Row { a: s.c[0].clone(), rel: Rel::Eq, b: p.target - s.d[0] }),
        }
    }
    let r = solve_mip(&lp, &p.ints, ctl);
    let status = match r.end {
        MipEnd::Optimal if optimising => SolverStatus::Optimal,
        MipEnd::Optimal => SolverStatus::Satisfied,
        MipEnd::Infeasible => SolverStatus::Infeasible,
        MipEnd::Unbounded => SolverStatus::Unbounded,
        MipEnd::Numerical => SolverStatus::Numerical,
        MipEnd::Halted(h) => limit(h)?,
    };
    let predicted = r.x.as_ref().map(|x| s.c.iter().zip(&s.d).map(|(c, d)| c.iter().zip(x).map(|(c, x)| c * x).sum::<f64>() + d).collect());
    Ok(Outcome { status, cell: None, x: r.x, predicted })
}

fn nonlinear(f: &mut Sheet, p: &Problem, x0: &[f64], multistart: bool, ctl: &mut Control) -> Result<Outcome> {
    let first = usize::from(p.objective.is_some());
    let goal = p.objective.map(|_| p.goal);
    let mut eq: Vec<bool> = p.rows.iter().map(|r| r.1 == Rel::Eq).collect();
    if goal == Some(SolverGoal::Value) {
        eq.push(true);
    }
    let mut broken: Option<String> = None;
    let result = {
        let mut eval = |x: &[f64]| {
            let y = f.at(x).map_err(Stop::Failed)?;
            if broken.is_none() {
                broken = f.undefined(&y);
            }
            let mut s = Sample { f: 0.0, g: Vec::with_capacity(eq.len()), tol: Vec::with_capacity(eq.len()) };
            for (i, (_, rel, _)) in p.rows.iter().enumerate() {
                let (l, r) = (y[first + 2 * i], y[first + 2 * i + 1]);
                s.g.push(if *rel == Rel::Ge { r - l } else { l - r });
                s.tol.push(if r.is_finite() { tolerance(r) } else { PRECISION });
            }
            match goal {
                Some(SolverGoal::Max) => s.f = -y[0],
                Some(SolverGoal::Min) => s.f = y[0],
                Some(SolverGoal::Value) => {
                    s.g.push(y[0] - p.target);
                    s.tol.push(tolerance(p.target));
                }
                None => {}
            }
            Ok(s)
        };
        let spec = NlpSpec { x0, lb: &p.lb, ub: &p.ub, ints: &p.ints, eq: &eq, starts: if multistart { 30 } else { 0 } };
        solve_nlp(&mut eval, &spec, ctl)?
    };
    let optimising = matches!(goal, Some(SolverGoal::Max | SolverGoal::Min));
    let status = match result.end {
        NlpEnd::Local | NlpEnd::Stalled if !optimising => SolverStatus::Satisfied,
        NlpEnd::Local => SolverStatus::Local,
        NlpEnd::Stalled => SolverStatus::Stalled,
        NlpEnd::NoFeasible => SolverStatus::NotFound,
        NlpEnd::Diverges => SolverStatus::Diverges,
        NlpEnd::Undefined => return Ok(Outcome::none(SolverStatus::CellError, broken)),
        NlpEnd::Halted(h) => limit(h)?,
    };
    Ok(Outcome { status, cell: None, x: result.x, predicted: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(cells: &[(&str, &str)]) -> Workbook {
        let mut wb = Workbook::new().unwrap();
        let cells: Vec<(i32, i32, String)> = cells
            .iter()
            .map(|(a, v)| {
                let (r, c) = corner(a).unwrap();
                (r, c, v.to_string())
            })
            .collect();
        wb.set_inputs(0, &cells).unwrap();
        wb
    }

    fn model(objective: &str, goal: SolverGoal, variables: &str, constraints: &[(&str, SolverOp, &str)], method: SolverMethod) -> SolverModel {
        SolverModel {
            objective: objective.into(),
            goal,
            variables: variables.into(),
            constraints: constraints.iter().map(|(l, op, r)| SolverConstraint { left: l.to_string(), op: *op, right: r.to_string() }).collect(),
            method,
            ..Default::default()
        }
    }

    fn solve(wb: &mut Workbook, m: SolverModel) -> SolverResult {
        wb.set_solver_model(m).unwrap();
        wb.solve(0).unwrap()
    }

    fn found(r: &SolverResult) -> Vec<f64> {
        r.values.iter().map(|v| v.value).collect()
    }

    fn near(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() <= tol, "{a} is not {b}");
    }

    use SolverGoal::{Max, Min, Value};
    use SolverMethod::{Lp as Linear, Nonlinear};
    use SolverOp::{Bin, Eq, Ge, Int, Le};

    /// Wyndor Glass: 36 at (2, 6).
    fn product_mix() -> Workbook {
        book(&[("B3", "3"), ("C3", "5"), ("D2", "=B2*B3+C2*C3"), ("D5", "=B2"), ("E5", "4"), ("D6", "=2*C2"), ("E6", "12"), ("D7", "=3*B2+2*C2"), ("E7", "18")])
    }

    #[test]
    fn product_mix_is_kept_as_one_undo_step() {
        let mut wb = product_mix();
        wb.set_input(0, 2, 2, "1").unwrap();
        let r = solve(&mut wb, model("$D$2", Max, "$B$2:$C$2", &[("$D$5:$D$7", Le, "$E$5:$E$7")], Linear));
        assert_eq!((r.status, found(&r), r.objective, r.objective_before), (SolverStatus::Optimal, vec![2.0, 6.0], Some(36.0), Some(3.0)));
        // Solving leaves the sheet alone, blank cells included.
        assert_eq!(wb.value(0, 2, 2).unwrap(), Scalar::Number(1.0));
        assert_eq!(wb.value(0, 2, 3).unwrap(), Scalar::Empty);
        assert_eq!(wb.value(0, 2, 4).unwrap(), Scalar::Number(3.0));
        let keep: Vec<_> = r.values.iter().map(|v| (v.row, v.col, v.value)).collect();
        wb.keep_solution(0, &keep).unwrap();
        assert_eq!(wb.value(0, 2, 4).unwrap(), Scalar::Number(36.0));
        wb.undo().unwrap();
        assert_eq!(wb.value(0, 2, 4).unwrap(), Scalar::Number(3.0));
        assert_eq!(wb.value(0, 2, 3).unwrap(), Scalar::Empty);
        assert_eq!(wb.solver_model(0).variables, "$B$2:$C$2");
        // The nonlinear method gets there too, but does not call it proven.
        let r = solve(&mut wb, model("D2", Max, "B2:C2", &[("D5:D7", Le, "E5:E7")], Nonlinear));
        assert_eq!(r.status, SolverStatus::Local);
        near(r.objective.unwrap(), 36.0, 1e-4);
    }

    #[test]
    fn transportation() {
        // Supplies 20, 30, 25; demands 10, 35, 30 (balanced). The optimum is
        // found again below over every whole shipment.
        let cost = [[2.0, 3.0, 1.0], [5.0, 4.0, 8.0], [5.0, 6.0, 8.0]];
        let (supply, demand) = ([20, 30, 25], [10, 35, 30]);
        let mut cells: Vec<(String, String)> = Vec::new();
        for i in 0..3 {
            for j in 0..3 {
                cells.push((format!("{}{}", ["B", "C", "D"][j], i + 1), cost[i][j].to_string()));
            }
            cells.push((format!("E{}", i + 5), format!("=SUM(B{0}:D{0})", i + 5)));
            cells.push((format!("F{}", i + 5), supply[i].to_string()));
            let c = ["B", "C", "D"][i];
            cells.push((format!("{c}8"), format!("=SUM({c}5:{c}7)")));
            cells.push((format!("{c}9"), demand[i].to_string()));
        }
        cells.push(("G1".into(), "=SUMPRODUCT(B1:D3,B5:D7)".into()));
        let mut wb = book(&cells.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>());
        let r = solve(&mut wb, model("G1", Min, "B5:D7", &[("E5:E7", Le, "F5:F7"), ("B8:D8", Ge, "B9:D9")], Linear));
        let mut least = f64::INFINITY;
        for a in 0..=10 {
            for b in 0..=10 - a {
                for c in 0..=20 - a {
                    for d in 0..=(30 - b).min(35 - c) {
                        let x = [[a, c, 20 - a - c], [b, d, 30 - b - d], [10 - a - b, 35 - c - d, 0]];
                        let last = 30 - x[0][2] - x[1][2];
                        if last < 0 || x[2][0] + x[2][1] + last != 25 {
                            continue;
                        }
                        let total: f64 = (0..3).flat_map(|i| (0..3).map(move |j| (i, j))).map(|(i, j)| cost[i][j] * f64::from(if (i, j) == (2, 2) { last } else { x[i][j] })).sum();
                        least = least.min(total);
                    }
                }
            }
        }
        assert_eq!(r.status, SolverStatus::Optimal);
        near(r.objective.unwrap(), least, 1e-6);
    }

    #[test]
    fn knapsack_with_binary_cells() {
        // The well-known 10-item instance: 309 with weight 165.
        let weight = [23, 31, 29, 44, 53, 38, 63, 85, 89, 82];
        let value = [92, 57, 49, 68, 60, 43, 67, 84, 87, 72];
        let mut cells = vec![("E1".to_string(), "=SUMPRODUCT(A1:A10,B1:B10)".to_string()), ("E2".into(), "=SUMPRODUCT(A1:A10,C1:C10)".into())];
        for i in 0..10 {
            cells.push((format!("B{}", i + 1), value[i].to_string()));
            cells.push((format!("C{}", i + 1), weight[i].to_string()));
        }
        let mut wb = book(&cells.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>());
        let r = solve(&mut wb, model("E1", Max, "A1:A10", &[("A1:A10", Bin, ""), ("E2", Le, "165")], Linear));
        assert_eq!((r.status, r.objective), (SolverStatus::Optimal, Some(309.0)));
        assert_eq!(found(&r), [1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn whole_numbers_and_the_target_value() {
        let mut wb = book(&[("A1", "0"), ("B1", "0"), ("C1", "=5*A1+4*B1"), ("C2", "=6*A1+4*B1"), ("C3", "=A1+2*B1")]);
        let limits = [("C2", Le, "24"), ("C3", Le, "6"), ("A1:B1", Int, "")];
        let r = solve(&mut wb, model("C1", Max, "A1:B1", &limits, Linear));
        assert_eq!((r.status, found(&r)), (SolverStatus::Optimal, vec![4.0, 0.0]));
        let r = solve(&mut wb, SolverModel { target: 13.0, ..model("C1", Value, "A1:B1", &limits, Linear) });
        assert_eq!((r.status, found(&r)), (SolverStatus::Satisfied, vec![1.0, 2.0]));
        let r = solve(&mut wb, SolverModel { target: 1000.0, ..model("C1", Value, "A1:B1", &limits, Linear) });
        assert_eq!((r.status, r.values.len()), (SolverStatus::Infeasible, 0));
        // No objective: any values that meet the constraints.
        let r = solve(&mut wb, model("", Max, "A1:B1", &[("C1", Eq, "9"), ("A1:B1", Int, "")], Linear));
        assert_eq!((r.status, found(&r), r.objective), (SolverStatus::Satisfied, vec![1.0, 1.0], None));
        let r = solve(&mut wb, SolverModel { target: 7.0, ..model("C1", Value, "A1", &[], Nonlinear) });
        assert_eq!(r.status, SolverStatus::Satisfied);
        near(found(&r)[0], 1.4, 1e-5);
    }

    #[test]
    fn infeasible_unbounded_and_degenerate() {
        let mut wb = book(&[("A1", "5"), ("B1", "5"), ("C1", "=A1+B1"), ("C2", "=A1-B1")]);
        let r = solve(&mut wb, model("C1", Max, "A1:B1", &[("C1", Le, "1"), ("C1", Ge, "3")], Linear));
        assert_eq!((r.status, r.values.len()), (SolverStatus::Infeasible, 0));
        let r = solve(&mut wb, model("C1", Max, "A1:B1", &[("C1", Le, "1"), ("C1", Ge, "3")], Nonlinear));
        assert_eq!((r.status, r.values.len()), (SolverStatus::NotFound, 0));
        let r = solve(&mut wb, model("C1", Max, "A1:B1", &[("C2", Le, "1")], Linear));
        assert_eq!((r.status, r.values.len()), (SolverStatus::Unbounded, 0));
        let r = solve(&mut wb, model("C1", Max, "A1:B1", &[("C2", Le, "1")], Nonlinear));
        assert_eq!((r.status, r.values.len()), (SolverStatus::Diverges, 0));
        assert_eq!(wb.value(0, 1, 3).unwrap(), Scalar::Number(10.0));
        // Beale's cycling example: −0.05.
        let mut wb = book(&[
            ("F1", "=-0.75*A1+150*B1-0.02*C1+6*D1"),
            ("F2", "=0.25*A1-60*B1-0.04*C1+9*D1"),
            ("F3", "=0.5*A1-90*B1-0.02*C1+3*D1"),
        ]);
        let r = solve(&mut wb, model("F1", Min, "A1:D1", &[("F2:F3", Le, "0"), ("C1", Le, "1")], Linear));
        assert_eq!(r.status, SolverStatus::Optimal);
        near(r.objective.unwrap(), -0.05, 1e-9);
    }

    #[test]
    fn linear_method_refuses_other_models() {
        let mut wb = book(&[("A1", "1"), ("B1", "=A1^2"), ("B2", "=IF(A1>50,A1*2,A1)"), ("B3", "=1/(A1-1)"), ("B4", "=3*A1")]);
        let r = solve(&mut wb, model("B1", Min, "A1", &[], Linear));
        assert_eq!((r.status, r.cell.as_deref(), r.values.len()), (SolverStatus::NotLinear, Some("$B$1"), 0));
        let r = solve(&mut wb, model("B4", Max, "A1", &[("B2", Le, "500")], Linear));
        assert_eq!((r.status, r.cell.as_deref()), (SolverStatus::NotLinear, Some("$B$2")));
        let r = solve(&mut wb, model("B3", Min, "A1", &[], Linear));
        assert_eq!((r.status, r.cell.as_deref()), (SolverStatus::CellError, Some("$B$3")));
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(1.0));
    }

    #[test]
    fn economic_order_quantity() {
        // Demand 1000, order cost 10, holding cost 0.5: 200 a time, cost 100.
        let mut wb = book(&[("A1", "1"), ("B1", "=1000*10/A1+0.5*A1/2")]);
        let r = solve(&mut wb, model("B1", Min, "A1", &[], Nonlinear));
        assert_eq!(r.status, SolverStatus::Local);
        near(found(&r)[0], 200.0, 0.1);
        near(r.objective.unwrap(), 100.0, 1e-5);
    }

    #[test]
    fn negative_values_only_where_allowed() {
        let mut wb = book(&[("A1", "0"), ("B1", "=A1"), ("C1", "-5"), ("D1", "=-3")]);
        let m = model("B1", Min, "A1", &[("A1", Le, "9")], Linear);
        assert_eq!(found(&solve(&mut wb, m.clone())), [0.0]);
        let free = solve(&mut wb, SolverModel { non_negative: false, ..m });
        assert_eq!(free.status, SolverStatus::Unbounded);
        // A variable with a lower limit of its own, in a cell or by formula.
        assert_eq!(found(&solve(&mut wb, model("B1", Min, "A1", &[("A1", Ge, "C1")], Linear))), [-5.0]);
        assert_eq!(found(&solve(&mut wb, model("B1", Min, "A1", &[("A1", Ge, "D1")], Linear))), [-3.0]);
    }

    #[test]
    fn a_limit_is_never_called_optimal() {
        let mut wb = book(&[("A1", "0"), ("B1", "0"), ("C1", "=2*A1-2*B1"), ("D1", "=A1")]);
        let m = SolverModel { max_iterations: 300, ..model("D1", Min, "A1:B1", &[("C1", Eq, "1"), ("A1:B1", Int, "")], Linear) };
        let r = solve(&mut wb, m);
        assert_eq!((r.status, r.values.len()), (SolverStatus::IterationLimit, 0));
        let r = solve(&mut wb, SolverModel { max_iterations: 2, ..model("D1", Min, "A1:B1", &[("C1", Ge, "1")], Nonlinear) });
        assert_eq!(r.status, SolverStatus::IterationLimit);
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(0.0));
    }

    #[test]
    fn cancelling_leaves_the_sheet_alone() {
        // Branching here never ends by itself.
        let mut wb = book(&[("A1", "7"), ("B1", "8"), ("C1", "=2*A1-2*B1"), ("D1", "=A1")]);
        let m = SolverModel { max_iterations: u32::MAX, ..model("D1", Min, "A1:B1", &[("C1", Eq, "1"), ("A1:B1", Int, "")], Linear) };
        wb.set_solver_model(m).unwrap();
        let monitor = wb.data().monitor();
        let canceller = std::thread::spawn(move || {
            while monitor.snapshot().bytes_done == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
            monitor.cancel();
        });
        assert!(matches!(wb.solve(0), Err(CellxError::Cancelled)));
        canceller.join().unwrap();
        assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(7.0));
        assert_eq!(wb.value(0, 1, 4).unwrap(), Scalar::Number(7.0));
    }

    #[test]
    fn data_tables_are_not_trusted_blindly() {
        // E4 is a result of a data table over A1, which the search does not see.
        let mut wb = book(&[("A1", "1"), ("A2", "2"), ("D4", "10"), ("E3", "=A1*A2"), ("G1", "=A1+E4")]);
        wb.add_data_table(0, CellRange { r0: 3, c0: 4, r1: 4, c1: 5 }, None, Some("A2")).unwrap();
        assert_eq!(wb.value(0, 1, 7).unwrap(), Scalar::Number(11.0));
        let r = solve(&mut wb, model("G1", Max, "A1", &[("A1", Le, "5")], Linear));
        assert_eq!((r.status, r.values.len()), (SolverStatus::NotRecalculated, 0));
        assert_eq!(wb.value(0, 1, 7).unwrap(), Scalar::Number(11.0));
        // A model beside the table is fine.
        let r = solve(&mut wb, model("E3", Max, "A1", &[("A1", Le, "5")], Linear));
        assert_eq!((r.status, r.objective), (SolverStatus::Optimal, Some(10.0)));
    }

    #[test]
    fn mistakes_in_the_model_are_named() {
        let mut wb = book(&[("A1", "1"), ("B1", "=A1"), ("C1", "글")]);
        for m in [
            model("B1", Max, "", &[], Linear),
            model("A1", Max, "A1", &[], Linear),
            model("B1", Max, "B1", &[], Linear),
            model("B1", Max, "C1", &[], Linear),
            model("B1", Max, "Sheet9!A1", &[], Linear),
            model("B1", Max, "#REF!", &[], Linear),
            model("B1", Max, "A1:XFD9", &[], Linear),
            model("B1", Max, "A1", &[("B1", Int, "")], Linear),
            model("B1", Max, "A1", &[("A1:A3", Le, "D1:D2")], Linear),
            model("B1", Max, "A1", &[("A1", Le, "")], Linear),
        ] {
            wb.set_solver_model(m.clone()).unwrap();
            assert!(matches!(wb.solve(0), Err(CellxError::Calc(_))), "{m:?}");
        }
        wb.protect_sheet(0, None, Default::default()).unwrap();
        wb.set_solver_model(model("B1", Max, "A1", &[("A1", Le, "3")], Linear)).unwrap();
        assert!(wb.solve(0).is_err());
    }

    #[test]
    fn models_follow_the_sheet_and_the_project_file() {
        let mut wb = product_mix();
        wb.set_solver_model(model("$D$2", Max, "$B$2:$C$2", &[("$D$5:$D$7", Le, "$E$5:$E$7"), ("B2", Le, "100")], Linear)).unwrap();
        wb.insert_rows(0, 1, 2).unwrap();
        let m = wb.solver_model(0);
        assert_eq!((m.objective.as_str(), m.variables.as_str()), ("$D$4", "$B$4:$C$4"));
        assert_eq!((m.constraints[0].left.as_str(), m.constraints[1].right.as_str()), ("$D$7:$D$9", "100"));
        assert_eq!(wb.solve(0).unwrap().objective, Some(36.0));
        assert!(wb.has_project_metadata());
        let path = crate::project::new_work_dir().unwrap().join("solver.cellx");
        crate::project::save_project(&mut wb, &path).unwrap();
        let mut back = crate::project::open_project(&path).unwrap();
        assert_eq!(back.solver_model(0), m);
        assert_eq!(back.solve(0).unwrap().status, SolverStatus::Optimal);
        // Another sheet has its own model, and it goes with the sheet.
        let s = back.add_sheet().unwrap();
        assert_eq!(back.solver_model(s), SolverModel { sheet: s, ..Default::default() });
        back.move_sheet(0, 1).unwrap();
        assert_eq!(back.solver_model(1).variables, m.variables);
        back.delete_sheet(1).unwrap();
        assert!(back.solver_models().is_empty());
        back.undo().unwrap();
        assert_eq!(back.solver_model(1).variables, m.variables);
    }
}
