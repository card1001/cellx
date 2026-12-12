//! LINEST, LOGEST, TREND and GROWTH.
//!
//! The fit follows what Excel's saved values show (IronCalc test files
//! `LINEST_LOGEST_issue_1599.xlsx`, `TREND_GROWTH_issue_1803.xlsx` and
//! `LINEST_cubic.xlsx`):
//! - With a constant term the data are centred first, so a constant X column
//!   (or any X column with a single row) is left out with a 0 coefficient and
//!   the intercept is the mean of y.
//! - The remaining columns go through a Householder QR with column pivoting
//!   (largest remaining norm first). A column whose remaining norm falls below
//!   `COLLINEAR_TOL` times its own norm is collinear with the columns already
//!   chosen: Excel gives it a 0 coefficient and a 0 standard error, and it does
//!   not count towards the degrees of freedom. `LINEST_cubic.xlsx` Sheet4 puts
//!   Excel's cut-off between 3.96e-7 (dropped) and 7.75e-7 (kept); Sheet3 shows
//!   that the larger of two proportional columns is kept.
//! - A constant X column does count towards the degrees of freedom
//!   (`LINEST_cubic.xlsx` Sheet3 and Sheet5: df 2 for `{3;3;3;3}`).
//! - known_y as a column takes the columns of known_x as variables; as a row,
//!   the rows of known_x; as a 2-D block, known_x must have the same shape and
//!   is one variable. Any other shape is #REF!.
//! - Empty cells, text or logical values in the data are #VALUE!.
//! - The logical arguments take TRUE/FALSE, numbers and the texts "TRUE" and
//!   "FALSE" (other text is #VALUE!); an empty cell is FALSE, an omitted
//!   argument the default, a range its first cell. An array of them gives an
//!   array of results, each the top-left value of the function for that entry.

use crate::expressions::parser::ArrayNode;
use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

/// Relative remaining norm under which an X column counts as collinear with
/// the columns already in the fit (see the module comment).
const COLLINEAR_TOL: f64 = 5.5e-7;

type Matrix = Vec<Vec<f64>>;

// ─── Fit ─────────────────────────────────────────────────────────────────────

/// Result of a least-squares fit. Coefficients are per X variable in input
/// order (not Excel's reversed output order).
struct Fit {
    coef: Vec<f64>,
    intercept: f64,
    se: Vec<f64>,
    se_intercept: f64,
    r_squared: f64,
    se_y: f64,
    /// None when Excel shows #NUM! (no residual degrees of freedom, a perfect
    /// fit or no variable left in the model).
    f_stat: Option<f64>,
    df: f64,
    ss_reg: f64,
    ss_res: f64,
}

/// Least squares of `y` on the `p` columns of `x` (n rows), with an intercept
/// when `const_term`.
fn fit(y: &[f64], x: &[Vec<f64>], p: usize, const_term: bool) -> Fit {
    let n = y.len();
    let nf = n as f64;
    let mean = |v: &mut dyn Iterator<Item = f64>| v.sum::<f64>() / nf;
    let (xm, ym): (Vec<f64>, f64) = if const_term {
        (
            (0..p).map(|j| mean(&mut x.iter().map(|r| r[j]))).collect(),
            mean(&mut y.iter().copied()),
        )
    } else {
        (vec![0.0; p], 0.0)
    };
    // Column-major, centred when there is a constant term.
    let mut a: Matrix = (0..p)
        .map(|j| x.iter().map(|r| r[j] - xm[j]).collect())
        .collect();
    let mut b: Vec<f64> = y.iter().map(|v| v - ym).collect();
    let ss_tot: f64 = b.iter().map(|v| v * v).sum();

    // A constant column (all zero without a constant term) is left out but
    // still counts as a parameter.
    let constant: Vec<bool> = (0..p)
        .map(|j| {
            if const_term {
                x.iter().all(|r| r[j] == x[0][j])
            } else {
                x.iter().all(|r| r[j] == 0.0)
            }
        })
        .collect();
    let norm = |v: &[f64]| v.iter().map(|t| t * t).sum::<f64>().sqrt();
    let full_norm: Vec<f64> = a.iter().map(|c| norm(c)).collect();
    let mut active: Vec<usize> = (0..p)
        .filter(|&j| !constant[j] && full_norm[j] > 0.0)
        .collect();

    // With a constant term, first the reflection that takes the column of
    // ones to the first axis, as a QR of [1 X] would start. The centred data
    // are orthogonal to that column, so its row stays 0 and the fit uses the
    // rows after it. This only decides which part of y a constant X column
    // takes (see below): Excel's LINEST({2;4;7;8},{3;3;3;3},TRUE,TRUE) has
    // SS_reg 1/36, the square of that reflected y's second entry.
    let start = const_term as usize;
    if const_term && n > 1 {
        let alpha = -nf.sqrt();
        let mut v = vec![1.0; n];
        v[0] -= alpha;
        let vn: f64 = v.iter().map(|t| t * t).sum();
        let reflect = |col: &mut [f64]| {
            let s: f64 = v.iter().zip(col.iter()).map(|(vi, ci)| vi * ci).sum();
            let f = 2.0 * s / vn;
            for (ci, vi) in col.iter_mut().zip(v.iter()) {
                *ci -= f * vi;
            }
            col[0] = 0.0;
        };
        for col in a.iter_mut() {
            reflect(col);
        }
        reflect(&mut b);
    }

    // Householder QR with column pivoting.
    let mut order: Vec<usize> = Vec::new();
    let mut row = start;
    while !active.is_empty() && row < n {
        let norms: Vec<(usize, f64)> = active.iter().map(|&j| (j, norm(&a[j][row..]))).collect();
        let kept: Vec<(usize, f64)> = norms
            .into_iter()
            .filter(|&(j, nr)| nr > COLLINEAR_TOL * full_norm[j])
            .collect();
        if kept.is_empty() {
            break;
        }
        let (pivot, pnorm) =
            kept.iter().copied().fold(
                (usize::MAX, -1.0),
                |acc, c| if c.1 > acc.1 { c } else { acc },
            );
        active = kept.iter().map(|c| c.0).filter(|&j| j != pivot).collect();

        // A 0 leading entry reflects to +norm: with it Excel's
        // LINEST({2;4;7;8},{3,1;3,2;3,3;3,4},TRUE,TRUE) statistics come out.
        let alpha = if a[pivot][row] > 0.0 { -pnorm } else { pnorm };
        let mut v: Vec<f64> = a[pivot][row..].to_vec();
        v[0] -= alpha;
        let vn: f64 = v.iter().map(|t| t * t).sum();
        if vn > 0.0 {
            let reflect = |col: &mut [f64]| {
                let s: f64 = v.iter().zip(col.iter()).map(|(vi, ci)| vi * ci).sum();
                let f = 2.0 * s / vn;
                for (ci, vi) in col.iter_mut().zip(v.iter()) {
                    *ci -= f * vi;
                }
            };
            for &j in &active {
                reflect(&mut a[j][row..]);
            }
            reflect(&mut b[row..]);
        }
        a[pivot][row] = alpha;
        for t in &mut a[pivot][row + 1..] {
            *t = 0.0;
        }
        order.push(pivot);
        row += 1;
    }
    let k = order.len();

    // Back substitution: R[r][c] = a[order[c]][start + r].
    let rr = |r: usize, c: usize| a[order[c]][start + r];
    let mut sol = vec![0.0; k];
    for r in (0..k).rev() {
        let mut s = b[start + r];
        for c in r + 1..k {
            s -= rr(r, c) * sol[c];
        }
        sol[r] = s / rr(r, r);
    }
    let mut coef = vec![0.0; p];
    for (c, &j) in order.iter().enumerate() {
        coef[j] = sol[c];
    }
    let intercept = if const_term {
        ym - (0..p).map(|j| coef[j] * xm[j]).sum::<f64>()
    } else {
        0.0
    };

    // A constant column takes the next row of the decomposition as it is (no
    // reflection), so that row's part of y counts as explained: Excel's
    // LINEST({2;4;7;8},{0;0;0;0},FALSE,TRUE) has SS_reg 4 = 2² and F with one
    // variable (`LINEST_cubic.xlsx` Sheet5).
    let n_constant = constant.iter().filter(|&&c| c).count();
    let slots = (start + k + n_constant).min(n);
    let ss_res: f64 = b[slots..].iter().map(|v| v * v).sum();
    let ss_reg: f64 = b[start.min(slots)..slots].iter().map(|v| v * v).sum();
    let df = (n as i64 - k as i64 - n_constant as i64 - const_term as i64).max(0) as f64;
    let var = if df > 0.0 { ss_res / df } else { 0.0 };

    // (R^T R)^-1 = R^-1 R^-T; R^-1 by back substitution, column by column.
    let mut rinv = vec![vec![0.0; k]; k];
    for col in 0..k {
        for r in (0..=col).rev() {
            let mut s = if r == col { 1.0 } else { 0.0 };
            for c in r + 1..=col {
                s -= rr(r, c) * rinv[c][col];
            }
            rinv[r][col] = s / rr(r, r);
        }
    }
    let mut se = vec![0.0; p];
    for (r, &j) in order.iter().enumerate() {
        let d: f64 = rinv[r].iter().map(|t| t * t).sum();
        se[j] = (var * d).sqrt();
    }
    let se_intercept = if const_term {
        // Var(b0) = var * (1/n + xm' (R^T R)^-1 xm)
        let q: f64 = (0..k)
            .map(|l| {
                (0..k)
                    .map(|r| rinv[r][l] * xm[order[r]])
                    .sum::<f64>()
                    .powi(2)
            })
            .sum();
        (var * (1.0 / nf + q)).sqrt()
    } else {
        f64::NAN
    };

    let r_squared = if ss_tot > 0.0 { ss_reg / ss_tot } else { 1.0 };
    let n_vars = k + n_constant;
    let f_stat = if df > 0.0 && n_vars > 0 && ss_res > 0.0 {
        Some((ss_reg / n_vars as f64) / (ss_res / df))
    } else {
        None
    };

    Fit {
        coef,
        intercept,
        se,
        se_intercept,
        r_squared,
        se_y: var.sqrt(),
        f_stat,
        df,
        ss_reg,
        ss_res,
    }
}

// ─── Data ────────────────────────────────────────────────────────────────────

/// How the X variables are laid out in known_x (and so in new_x).
#[derive(Clone, Copy, PartialEq)]
enum Layout {
    /// One variable: new_x is used element by element in its own shape.
    Single,
    /// known_y is a column: each column of known_x is a variable.
    Columns,
    /// known_y is a row: each row of known_x is a variable.
    Rows,
}

struct RegressionData {
    y: Vec<f64>,
    /// n rows × p variables
    x: Matrix,
    p: usize,
    layout: Layout,
    /// known_x as given (or the generated 1, 2, 3, ... in known_y's shape),
    /// the default new_x.
    x_input: Matrix,
}

fn is_omitted(arg: Option<&Node>) -> bool {
    matches!(arg, None | Some(Node::EmptyArgKind))
}

fn value_error(cell: CellReferenceIndex, msg: &str) -> CalcResult {
    CalcResult::new_error(Error::VALUE, cell, msg.to_string())
}

impl<'a> Model<'a> {
    /// All values of a data argument as a matrix. Anything that is not a
    /// number (an empty cell, text, a logical value) is #VALUE!.
    fn regression_matrix(
        &mut self,
        arg: &Node,
        cell: CellReferenceIndex,
    ) -> Result<Matrix, CalcResult> {
        match self.evaluate_node_in_context(arg, cell) {
            CalcResult::Range { left, right } => {
                let mut matrix = Vec::new();
                for row in left.row..=right.row {
                    let mut mrow = Vec::new();
                    for column in left.column..=right.column {
                        match self.evaluate_cell(CellReferenceIndex {
                            sheet: left.sheet,
                            row,
                            column,
                        }) {
                            CalcResult::Number(v) => mrow.push(v),
                            err @ CalcResult::Error { .. } => return Err(err),
                            _ => return Err(value_error(cell, "Regression: non-numeric data")),
                        }
                    }
                    matrix.push(mrow);
                }
                Ok(matrix)
            }
            CalcResult::Array(arr) => {
                let mut matrix = Vec::new();
                for row in arr {
                    let mut mrow = Vec::new();
                    for item in row {
                        match item {
                            ArrayNode::Number(v) => mrow.push(v),
                            ArrayNode::Error(e) => {
                                return Err(CalcResult::new_error(e, cell, String::new()))
                            }
                            _ => return Err(value_error(cell, "Regression: non-numeric data")),
                        }
                    }
                    matrix.push(mrow);
                }
                Ok(matrix)
            }
            CalcResult::Number(v) => Ok(vec![vec![v]]),
            err @ CalcResult::Error { .. } => Err(err),
            _ => Err(value_error(cell, "Regression: non-numeric data")),
        }
    }

    fn regression_data(
        &mut self,
        y_arg: &Node,
        x_arg: Option<&Node>,
        cell: CellReferenceIndex,
    ) -> Result<RegressionData, CalcResult> {
        let y_mat = self.regression_matrix(y_arg, cell)?;
        let (yr, yc) = (y_mat.len(), y_mat.first().map_or(0, |r| r.len()));
        if yr == 0 || yc == 0 {
            return Err(value_error(cell, "Regression: no data"));
        }
        let y: Vec<f64> = y_mat.iter().flatten().copied().collect();
        let n = y.len();
        let ref_error = || {
            CalcResult::new_error(
                Error::REF,
                cell,
                "Regression: known_y and known_x do not match".to_string(),
            )
        };

        let x_input = if is_omitted(x_arg) {
            let mut i = 0.0;
            (0..yr)
                .map(|_| {
                    (0..yc)
                        .map(|_| {
                            i += 1.0;
                            i
                        })
                        .collect()
                })
                .collect()
        } else {
            #[allow(clippy::unwrap_used)]
            self.regression_matrix(x_arg.unwrap(), cell)?
        };
        let (xr, xc) = (x_input.len(), x_input.first().map_or(0, |r| r.len()));

        let (x, p, layout): (Matrix, usize, Layout) = if yc == 1 {
            if xr != yr {
                return Err(ref_error());
            }
            (x_input.clone(), xc, Layout::Columns)
        } else if yr == 1 {
            if xc != yc {
                return Err(ref_error());
            }
            let x = (0..xc)
                .map(|i| (0..xr).map(|j| x_input[j][i]).collect())
                .collect();
            (x, xr, Layout::Rows)
        } else {
            if xr != yr || xc != yc {
                return Err(ref_error());
            }
            let x = x_input.iter().flatten().map(|&v| vec![v]).collect();
            (x, 1, Layout::Single)
        };
        let layout = if p == 1 { Layout::Single } else { layout };
        debug_assert_eq!(x.len(), n);
        Ok(RegressionData {
            y,
            x,
            p,
            layout,
            x_input,
        })
    }

    /// A logical argument (const or stats) as a grid of values; a single value
    /// is a 1×1 grid. A scalar error is returned as Err.
    fn regression_flag(
        &mut self,
        arg: Option<&Node>,
        default: bool,
        cell: CellReferenceIndex,
    ) -> Result<Vec<Vec<Result<bool, CalcResult>>>, CalcResult> {
        let node = match arg {
            None | Some(Node::EmptyArgKind) => return Ok(vec![vec![Ok(default)]]),
            Some(n) => n,
        };
        let scalar = |v: CalcResult| -> Result<bool, CalcResult> {
            match v {
                CalcResult::Boolean(b) => Ok(b),
                CalcResult::Number(f) => Ok(f != 0.0),
                CalcResult::EmptyCell => Ok(false),
                CalcResult::EmptyArg => Ok(default),
                CalcResult::String(s) => match s.to_uppercase().as_str() {
                    "TRUE" => Ok(true),
                    "FALSE" => Ok(false),
                    _ => Err(value_error(cell, "Expecting a logical value")),
                },
                err @ CalcResult::Error { .. } => Err(err),
                _ => Err(value_error(cell, "Expecting a logical value")),
            }
        };
        match self.evaluate_node_in_context(node, cell) {
            CalcResult::Range { left, .. } => {
                let v = self.evaluate_cell(left);
                Ok(vec![vec![Ok(scalar(v)?)]])
            }
            CalcResult::Array(arr) => {
                let grid: Vec<Vec<Result<bool, CalcResult>>> = arr
                    .into_iter()
                    .map(|row| {
                        row.into_iter()
                            .map(|item| {
                                scalar(match item {
                                    ArrayNode::Boolean(b) => CalcResult::Boolean(b),
                                    ArrayNode::Number(f) => CalcResult::Number(f),
                                    ArrayNode::String(s) => CalcResult::String(s),
                                    ArrayNode::Error(e) => {
                                        CalcResult::new_error(e, cell, String::new())
                                    }
                                    ArrayNode::Empty => CalcResult::EmptyCell,
                                })
                            })
                            .collect()
                    })
                    .collect();
                if grid.len() == 1 && grid[0].len() == 1 {
                    #[allow(clippy::unwrap_used)]
                    let only = grid.into_iter().next().unwrap().into_iter().next().unwrap();
                    return Ok(vec![vec![Ok(only?)]]);
                }
                Ok(grid)
            }
            v => Ok(vec![vec![Ok(scalar(v)?)]]),
        }
    }

    /// Evaluates the const (and stats) arguments, then `run` once, or once per
    /// entry when either is an array (keeping the top-left value of each).
    fn regression_broadcast(
        &mut self,
        const_arg: Option<&Node>,
        stats_arg: Option<&Node>,
        cell: CellReferenceIndex,
        run: &mut dyn FnMut(&mut Self, bool, bool) -> CalcResult,
    ) -> CalcResult {
        let consts = match self.regression_flag(const_arg, true, cell) {
            Ok(g) => g,
            Err(e) => return e,
        };
        let stats = match self.regression_flag(stats_arg, false, cell) {
            Ok(g) => g,
            Err(e) => return e,
        };
        let dims = |g: &Vec<Vec<Result<bool, CalcResult>>>| (g.len(), g[0].len());
        let ((cr, cc), (sr, sc)) = (dims(&consts), dims(&stats));
        if (cr, cc, sr, sc) == (1, 1, 1, 1) {
            if let (Ok(c), Ok(s)) = (&consts[0][0], &stats[0][0]) {
                return run(self, *c, *s);
            }
        }
        let pick = |g: &Vec<Vec<Result<bool, CalcResult>>>, i: usize, j: usize| {
            let (r, c) = (g.len(), g[0].len());
            let i = if r == 1 { 0 } else { i };
            let j = if c == 1 { 0 } else { j };
            if i < r && j < c {
                g[i][j].clone().map_err(|e| match e {
                    CalcResult::Error { error, .. } => error,
                    _ => Error::VALUE,
                })
            } else {
                Err(Error::NA)
            }
        };
        let mut out = Vec::new();
        for i in 0..cr.max(sr) {
            let mut row = Vec::new();
            for j in 0..cc.max(sc) {
                let item = match (pick(&consts, i, j), pick(&stats, i, j)) {
                    (Err(e), _) | (_, Err(e)) => ArrayNode::Error(e),
                    (Ok(c), Ok(s)) => match run(self, c, s) {
                        CalcResult::Array(a) => a[0][0].clone(),
                        CalcResult::Number(v) => ArrayNode::Number(v),
                        CalcResult::Error { error, .. } => ArrayNode::Error(error),
                        _ => ArrayNode::Error(Error::VALUE),
                    },
                };
                row.push(item);
            }
            out.push(row);
        }
        CalcResult::Array(out)
    }
}

// ─── Output ──────────────────────────────────────────────────────────────────

fn number_or_na(v: f64) -> ArrayNode {
    if v.is_finite() {
        ArrayNode::Number(v)
    } else {
        ArrayNode::Error(Error::NA)
    }
}

/// LINEST/LOGEST output: coefficients last variable first, intercept last;
/// with stats four more rows. `map` turns a coefficient into the output value
/// (exp for LOGEST).
fn regression_output(fit: &Fit, stats: bool, map: fn(f64) -> f64) -> CalcResult {
    let ncols = fit.coef.len() + 1;
    let mut row0: Vec<ArrayNode> = fit
        .coef
        .iter()
        .rev()
        .map(|&v| ArrayNode::Number(map(v)))
        .collect();
    row0.push(ArrayNode::Number(map(fit.intercept)));
    if !stats {
        return CalcResult::Array(vec![row0]);
    }
    let mut row1: Vec<ArrayNode> = fit.se.iter().rev().map(|&v| number_or_na(v)).collect();
    row1.push(number_or_na(fit.se_intercept));
    let pair = |a: ArrayNode, b: ArrayNode| {
        let mut row = vec![ArrayNode::Error(Error::NA); ncols];
        row[0] = a;
        if ncols > 1 {
            row[1] = b;
        }
        row
    };
    let row2 = pair(number_or_na(fit.r_squared), number_or_na(fit.se_y));
    let f = match fit.f_stat {
        Some(f) if f.is_finite() => ArrayNode::Number(f),
        _ => ArrayNode::Error(Error::NUM),
    };
    let row3 = pair(f, ArrayNode::Number(fit.df));
    let row4 = pair(number_or_na(fit.ss_reg), number_or_na(fit.ss_res));
    CalcResult::Array(vec![row0, row1, row2, row3, row4])
}

/// TREND/GROWTH values at new_x (see `Layout`).
fn regression_predict(
    fit: &Fit,
    data: &RegressionData,
    new_x: &Matrix,
    cell: CellReferenceIndex,
    map: fn(f64) -> f64,
) -> CalcResult {
    let predict = |xs: &mut dyn Iterator<Item = f64>| -> ArrayNode {
        let v = fit.intercept + xs.zip(fit.coef.iter()).map(|(x, c)| x * c).sum::<f64>();
        number_or_na(map(v))
    };
    let (r, c) = (new_x.len(), new_x.first().map_or(0, |row| row.len()));
    let ref_error = || {
        CalcResult::new_error(
            Error::REF,
            cell,
            "Regression: new_x does not match known_x".to_string(),
        )
    };
    let out: Vec<Vec<ArrayNode>> = match data.layout {
        Layout::Single => new_x
            .iter()
            .map(|row| {
                row.iter()
                    .map(|&x| predict(&mut std::iter::once(x)))
                    .collect()
            })
            .collect(),
        Layout::Columns => {
            if c != data.p {
                return ref_error();
            }
            new_x
                .iter()
                .map(|row| vec![predict(&mut row.iter().copied())])
                .collect()
        }
        Layout::Rows => {
            if r != data.p {
                return ref_error();
            }
            vec![(0..c)
                .map(|j| predict(&mut new_x.iter().map(|row| row[j])))
                .collect()]
        }
    };
    CalcResult::Array(out)
}

fn identity(v: f64) -> f64 {
    v
}

fn ln_y(data: &mut RegressionData, cell: CellReferenceIndex, name: &str) -> Result<(), CalcResult> {
    if data.y.iter().any(|&v| v <= 0.0) {
        return Err(CalcResult::new_error(
            Error::NUM,
            cell,
            format!("{name}: all known_y values must be positive"),
        ));
    }
    for v in &mut data.y {
        *v = v.ln();
    }
    Ok(())
}

// ─── Public function implementations ─────────────────────────────────────────

impl<'a> Model<'a> {
    fn linest_logest(&mut self, args: &[Node], cell: CellReferenceIndex, log: bool) -> CalcResult {
        if !(1..=4).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let mut data: Option<Result<RegressionData, CalcResult>> = None;
        let mut run = |model: &mut Self, const_term: bool, stats: bool| -> CalcResult {
            let data = data.get_or_insert_with(|| {
                let mut d = model.regression_data(&args[0], args.get(1), cell)?;
                if log {
                    ln_y(&mut d, cell, "LOGEST")?;
                }
                Ok(d)
            });
            match data {
                Ok(d) => {
                    let f = fit(&d.y, &d.x, d.p, const_term);
                    regression_output(&f, stats, if log { f64::exp } else { identity })
                }
                Err(e) => e.clone(),
            }
        };
        self.regression_broadcast(args.get(2), args.get(3), cell, &mut run)
    }

    fn trend_growth(&mut self, args: &[Node], cell: CellReferenceIndex, log: bool) -> CalcResult {
        if !(1..=4).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        type Prepared = Result<(RegressionData, Matrix), CalcResult>;
        let mut prepared: Option<Prepared> = None;
        let mut run = |model: &mut Self, const_term: bool, _stats: bool| -> CalcResult {
            let prepared = prepared.get_or_insert_with(|| {
                let mut d = model.regression_data(&args[0], args.get(1), cell)?;
                if log {
                    ln_y(&mut d, cell, "GROWTH")?;
                }
                let new_x = if is_omitted(args.get(2)) {
                    d.x_input.clone()
                } else {
                    model.regression_matrix(&args[2], cell)?
                };
                Ok((d, new_x))
            });
            match prepared {
                Ok((d, new_x)) => {
                    let f = fit(&d.y, &d.x, d.p, const_term);
                    regression_predict(&f, d, new_x, cell, if log { f64::exp } else { identity })
                }
                Err(e) => e.clone(),
            }
        };
        self.regression_broadcast(args.get(3), None, cell, &mut run)
    }

    // LINEST(known_y's, [known_x's], [const], [stats])
    pub(crate) fn fn_linest(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.linest_logest(args, cell, false)
    }

    // LOGEST(known_y's, [known_x's], [const], [stats]): y = b * m1^x1 * ...,
    // a linear fit of ln(y); the statistics are those of that fit.
    pub(crate) fn fn_logest(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.linest_logest(args, cell, true)
    }

    // TREND(known_y's, [known_x's], [new_x's], [const])
    pub(crate) fn fn_trend(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.trend_growth(args, cell, false)
    }

    // GROWTH(known_y's, [known_x's], [new_x's], [const])
    pub(crate) fn fn_growth(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.trend_growth(args, cell, true)
    }
}
