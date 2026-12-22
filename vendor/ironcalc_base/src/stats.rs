//! CellX: distribution functions for 데이터 분석, on top of the same statrs
//! routines that the worksheet functions use.

use statrs::distribution::{ContinuousCDF, Normal, StudentsT};
use statrs::function::beta::beta_reg;
use statrs::function::erf::erfc;

use crate::functions::statistical::{guarded_inverse, invert_cdf, polish_root, t_inverse};

/// P(|T| > |t|) with `df` degrees of freedom. NaN for unusable arguments.
pub fn t_two_tailed(t: f64, df: f64) -> f64 {
    if t.is_nan() || !(df > 0.0) {
        return f64::NAN;
    }
    guarded_inverse(|| beta_reg(df / 2.0, 0.5, df / (df + t * t)))
}

/// The x with P(|T| > x) = `p`, as T.INV.2T.
pub fn t_critical_two_tailed(p: f64, df: f64) -> f64 {
    if !(p > 0.0 && p <= 1.0 && df > 0.0) {
        return f64::NAN;
    }
    match StudentsT::new(0.0, 1.0, df) {
        Ok(d) => -t_inverse(&d, df, p / 2.0) + 0.0,
        Err(_) => f64::NAN,
    }
}

/// P(F > x), as F.DIST.RT, keeping its precision when it is tiny.
pub fn f_right_tail(x: f64, df1: f64, df2: f64) -> f64 {
    if !(x >= 0.0 && df1 > 0.0 && df2 > 0.0) {
        return f64::NAN;
    }
    if x.is_infinite() {
        return 0.0;
    }
    guarded_inverse(|| beta_reg(df2 / 2.0, df1 / 2.0, df2 / (df2 + df1 * x)))
}

/// The x with P(F > x) = `p`, as F.INV.RT.
pub fn f_inverse_right(p: f64, df1: f64, df2: f64) -> f64 {
    if !(p > 0.0 && p < 1.0 && df1 > 0.0 && df2 > 0.0) {
        return f64::NAN;
    }
    invert_cdf(|x| if x <= 0.0 { -1.0 } else { -f_right_tail(x, df1, df2) }, -p)
}

/// P(Z > z) of the standard normal distribution.
pub fn normal_right_tail(z: f64) -> f64 {
    0.5 * erfc(z / std::f64::consts::SQRT_2)
}

/// The z with P(Z > z) = `p`.
pub fn normal_inverse_right(p: f64) -> f64 {
    if !(p > 0.0 && p < 1.0) {
        return f64::NAN;
    }
    let Ok(d) = Normal::new(0.0, 1.0) else { return f64::NAN };
    let start = -guarded_inverse(|| d.inverse_cdf(p));
    polish_root(
        |z| normal_right_tail(z) - p,
        |z| -(-z * z / 2.0).exp() / (2.0 * std::f64::consts::PI).sqrt(),
        start,
    )
}
