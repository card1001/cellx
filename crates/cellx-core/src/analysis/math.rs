//! Sums and least squares that stay accurate on ill-conditioned data.

/// Neumaier's compensated sum.
pub fn sum(values: impl IntoIterator<Item = f64>) -> f64 {
    let (mut s, mut c) = (0.0_f64, 0.0_f64);
    for v in values {
        let t = s + v;
        c += if s.abs() >= v.abs() { (s - t) + v } else { (v - t) + s };
        s = t;
    }
    s + c
}

/// The mean and the deviations from it. The values are first shifted by one
/// of them, so that a large common offset does not eat the digits.
pub struct Centered {
    pub mean: f64,
    pub deviations: Vec<f64>,
}

impl Centered {
    pub fn new(x: &[f64]) -> Self {
        let n = x.len() as f64;
        let shift = x.first().copied().unwrap_or(0.0);
        let mut d: Vec<f64> = x.iter().map(|v| v - shift).collect();
        let m = sum(d.iter().copied()) / n;
        d.iter_mut().for_each(|v| *v -= m);
        let rest = sum(d.iter().copied()) / n;
        d.iter_mut().for_each(|v| *v -= rest);
        Centered { mean: shift + (m + rest), deviations: d }
    }

    /// Sum of squared deviations.
    pub fn ss(&self) -> f64 {
        sum(self.deviations.iter().map(|d| d * d))
    }

    /// Sample variance (n − 1); NaN for fewer than two values.
    pub fn variance(&self) -> f64 {
        if self.deviations.len() < 2 {
            return f64::NAN;
        }
        self.ss() / (self.deviations.len() - 1) as f64
    }
}

fn norm(x: &[f64]) -> f64 {
    let scale = x.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    if scale == 0.0 || !scale.is_finite() {
        return scale;
    }
    scale * sum(x.iter().map(|v| (v / scale) * (v / scale))).sqrt()
}

/// Why a least squares fit has no unique answer.
#[derive(Debug, PartialEq)]
pub enum Singular {
    /// Column `column` is all zeros, or all one value beside a constant term.
    Constant { column: usize },
    /// Column `column` is a linear combination of the earlier columns `of`.
    Dependent { column: usize, of: Vec<usize> },
}

/// A least squares fit of y on the columns of x.
pub struct Fit {
    /// The constant term and its standard error factor, when there is one.
    pub intercept: Option<(f64, f64)>,
    pub coefficients: Vec<f64>,
    /// Standard error of each coefficient divided by the residual standard error.
    pub error_factors: Vec<f64>,
    pub residuals: Vec<f64>,
    pub ss_regression: f64,
    pub ss_residual: f64,
}

fn reflect(u: &[f64], uu: f64, x: &mut [f64]) {
    let k = 2.0 * sum(u.iter().zip(x.iter()).map(|(a, b)| a * b)) / uu;
    for (xi, ui) in x.iter_mut().zip(u) {
        *xi -= k * ui;
    }
}

/// Householder QR of the columns (centered when there is a constant term,
/// then scaled to unit length). The normal equations are never formed.
/// Needs more rows than columns.
pub fn least_squares(y: &[f64], x: &[Vec<f64>], with_intercept: bool) -> Result<Fit, Singular> {
    let (n, p) = (y.len(), x.len());
    assert!(n > p && x.iter().all(|c| c.len() == n));
    let (mut columns, mut means, mut scales) = (Vec::with_capacity(p), Vec::with_capacity(p), Vec::with_capacity(p));
    // How much of a unit column can be rounding noise.
    let mut tolerance = 1e-12_f64;
    for (column, raw) in x.iter().enumerate() {
        let (mean, mut values) = if with_intercept {
            let c = Centered::new(raw);
            (c.mean, c.deviations)
        } else {
            (0.0, raw.clone())
        };
        let (length, full) = (norm(&values), norm(raw));
        if length == 0.0 || length <= 4.0 * f64::EPSILON * full {
            return Err(Singular::Constant { column });
        }
        values.iter_mut().for_each(|v| *v /= length);
        tolerance = tolerance.max(16.0 * f64::EPSILON * full / length);
        columns.push(values);
        means.push(mean);
        scales.push(length);
    }
    let (y_mean, mut qty) = if with_intercept {
        let c = Centered::new(y);
        (c.mean, c.deviations)
    } else {
        (0.0, y.to_vec())
    };

    // r[j] holds column j of R above the diagonal and the diagonal itself.
    let mut r: Vec<Vec<f64>> = Vec::with_capacity(p);
    let mut reflectors: Vec<(Vec<f64>, f64)> = Vec::with_capacity(p);
    for j in 0..p {
        let (head, rest) = columns.split_at_mut(j + 1);
        let column = &mut head[j];
        let length = norm(&column[j..]);
        if length <= tolerance {
            // Solve R c = (the part of this column along the earlier ones).
            let mut c = column[..j].to_vec();
            for i in (0..j).rev() {
                c[i] /= r[i][i];
                for k in 0..i {
                    c[k] -= r[i][k] * c[i];
                }
            }
            let of = (0..j).filter(|&i| c[i].abs() > 1e-7).collect();
            return Err(Singular::Dependent { column: j, of });
        }
        let alpha = if column[j] >= 0.0 { -length } else { length };
        let mut u = column[j..].to_vec();
        u[0] -= alpha;
        let uu = sum(u.iter().map(|v| v * v));
        for other in rest.iter_mut() {
            reflect(&u, uu, &mut other[j..]);
        }
        reflect(&u, uu, &mut qty[j..]);
        let mut rj = column[..j].to_vec();
        rj.push(alpha);
        r.push(rj);
        reflectors.push((u, uu));
    }

    let ss_regression = sum(qty[..p].iter().map(|v| v * v));
    let ss_residual = sum(qty[p..].iter().map(|v| v * v));
    // R b = Qᵀy.
    let mut b = qty[..p].to_vec();
    for i in (0..p).rev() {
        b[i] /= r[i][i];
        for k in 0..i {
            b[k] -= r[i][k] * b[i];
        }
    }
    // R⁻¹, column by column: the variance of bᵢ is the squared length of row i.
    let mut row_squares = vec![0.0; p];
    for col in 0..p {
        let mut e = vec![0.0; col + 1];
        e[col] = 1.0;
        for i in (0..=col).rev() {
            e[i] /= r[i][i];
            for k in 0..i {
                e[k] -= r[i][k] * e[i];
            }
        }
        for (s, v) in row_squares.iter_mut().zip(&e) {
            *s += v * v;
        }
    }
    let coefficients: Vec<f64> = b.iter().zip(&scales).map(|(b, s)| b / s).collect();
    let error_factors = row_squares.iter().zip(&scales).map(|(v, s)| v.sqrt() / s).collect();
    let intercept = with_intercept.then(|| {
        // Rᵀ w = (scaled means); var(a) = σ² (1/n + |w|²).
        let mut w: Vec<f64> = means.iter().zip(&scales).map(|(m, s)| m / s).collect();
        for i in 0..p {
            for k in 0..i {
                w[i] -= r[i][k] * w[k];
            }
            w[i] /= r[i][i];
        }
        let a = y_mean - sum(coefficients.iter().zip(&means).map(|(b, m)| b * m));
        (a, (1.0 / n as f64 + sum(w.iter().map(|v| v * v))).sqrt())
    });
    let mut residuals = qty;
    residuals[..p].fill(0.0);
    for (j, (u, uu)) in reflectors.iter().enumerate().rev() {
        reflect(u, *uu, &mut residuals[j..]);
    }
    Ok(Fit { intercept, coefficients, error_factors, residuals, ss_regression, ss_residual })
}
