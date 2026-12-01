use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

/// CellX: sums of a paired sample about its means (two passes), so large
/// values close together (1e9 + 1, 1e9 + 2, ...) keep their spread. The naive
/// n·Σx² − (Σx)² loses it to rounding (IronCalc issue 1827).
pub(crate) struct Paired {
    pub n: f64,
    pub mean_x: f64,
    pub mean_y: f64,
    pub sxx: f64,
    pub syy: f64,
    pub sxy: f64,
    pub pairs: Vec<(f64, f64)>,
}

/// The pairs where both values are numbers: x from `xs`, y from `ys`.
pub(crate) fn paired(xs: &[Option<f64>], ys: &[Option<f64>]) -> Paired {
    let pairs: Vec<(f64, f64)> = xs
        .iter()
        .zip(ys)
        .filter_map(|(x, y)| Some(((*x)?, (*y)?)))
        .collect();
    let n = pairs.len() as f64;
    let (mut mean_x, mut mean_y) = (0.0, 0.0);
    if n > 0.0 {
        mean_x = pairs.iter().map(|p| p.0).sum::<f64>() / n;
        mean_y = pairs.iter().map(|p| p.1).sum::<f64>() / n;
    }
    let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
    for (x, y) in &pairs {
        let (dx, dy) = (x - mean_x, y - mean_y);
        sxx += dx * dx;
        syy += dy * dy;
        sxy += dx * dy;
    }
    // Equal values have no spread, whatever the rounding of their mean.
    if pairs.windows(2).all(|w| w[0].0 == w[1].0) {
        sxx = 0.0;
    }
    if pairs.windows(2).all(|w| w[0].1 == w[1].1) {
        syy = 0.0;
    }
    Paired { n, mean_x, mean_y, sxx, syy, sxy, pairs }
}

impl Paired {
    /// The correlation coefficient, `None` when a side has no spread.
    pub fn correlation(&self) -> Option<f64> {
        let denom = (self.sxx * self.syy).sqrt();
        (denom != 0.0 && denom.is_finite()).then(|| self.sxy / denom)
    }

    /// The least-squares slope of y on x, `None` when x has no spread.
    pub fn slope(&self) -> Option<f64> {
        (self.sxx != 0.0 && self.sxx.is_finite()).then(|| self.sxy / self.sxx)
    }
}

impl<'a> Model<'a> {
    // CORREL(array1, array2) - Returns the correlation coefficient of two data sets
    pub(crate) fn fn_correl(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let (_, _, values_left, values_right) = match self.fn_get_two_matrices(args, cell) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let p = paired(&values_left, &values_right);
        if p.n < 2.0 {
            return CalcResult::new_error(
                Error::DIV,
                cell,
                "CORREL requires at least two numeric data points in each range".to_string(),
            );
        }
        match p.correlation() {
            Some(r) => CalcResult::Number(r),
            None => CalcResult::new_error(Error::DIV, cell, "Division by zero in CORREL".to_string()),
        }
    }

    // SLOPE(known_y's, known_x's) - Returns the slope of the linear regression line
    pub(crate) fn fn_slope(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let (_rows, _cols, values_y, values_x) = match self.fn_get_two_matrices(args, cell) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let p = paired(&values_x, &values_y);
        if p.n < 2.0 {
            return CalcResult::new_error(
                Error::DIV,
                cell,
                "SLOPE requires at least two numeric data points".to_string(),
            );
        }
        match p.slope() {
            Some(s) => CalcResult::Number(s),
            None => CalcResult::new_error(Error::DIV, cell, "Division by zero in SLOPE".to_string()),
        }
    }

    // INTERCEPT(known_y's, known_x's) - Returns the y-intercept of the linear regression line
    pub(crate) fn fn_intercept(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let (_rows, _cols, values_y, values_x) = match self.fn_get_two_matrices(args, cell) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let p = paired(&values_x, &values_y);
        if p.n < 2.0 {
            return CalcResult::new_error(
                Error::DIV,
                cell,
                "INTERCEPT requires at least two numeric data points".to_string(),
            );
        }
        match p.slope() {
            Some(s) => CalcResult::Number(p.mean_y - s * p.mean_x),
            None => {
                CalcResult::new_error(Error::DIV, cell, "Division by zero in INTERCEPT".to_string())
            }
        }
    }

    // STEYX(known_y's, known_x's) - Returns the standard error of the predicted y-values
    pub(crate) fn fn_steyx(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let (_rows, _cols, values_y, values_x) = match self.fn_get_two_matrices(args, cell) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let p = paired(&values_x, &values_y);
        // Need at least 3 points for STEYX (n - 2 in denominator)
        if p.n < 3.0 {
            return CalcResult::new_error(
                Error::DIV,
                cell,
                "STEYX requires at least three numeric data points".to_string(),
            );
        }
        let Some(slope) = p.slope() else {
            return CalcResult::new_error(Error::DIV, cell, "Division by zero in STEYX".to_string());
        };
        // Sum of squared residuals about the line through the means.
        let sse: f64 = p
            .pairs
            .iter()
            .map(|(x, y)| {
                let diff = (y - p.mean_y) - slope * (x - p.mean_x);
                diff * diff
            })
            .sum();
        let sey = (sse / (p.n - 2.0)).sqrt();
        if !sey.is_finite() {
            return CalcResult::new_error(Error::DIV, cell, "Numerical error in STEYX".to_string());
        }
        CalcResult::Number(sey)
    }
}
