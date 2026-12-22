//! CellX: additive exponential smoothing (ETS AAA) behind the FORECAST.ETS family.
//!
//! Excel documents that it uses "the AAA version of the Exponential Smoothing
//! algorithm" but not how it picks the starting level, trend and season, how it
//! optimizes the smoothing parameters, how it detects the season length or how
//! it widens the confidence interval. This is therefore a textbook AAA model
//! with choices of its own, and its results are close to Excel's, not equal:
//!
//! * recursions: additive Holt-Winters; without a season (length 1) Holt's
//!   linear method (AAN);
//! * start: with a season, level, trend and season from the first two seasons;
//!   without, a line fitted to the first ten points;
//! * alpha, beta, gamma in 0.001..=0.999 minimize the squared one-step errors
//!   (a coarse grid, then a pattern search);
//! * season length: peaks of the autocorrelation of the detrended values,
//!   kept only when the seasonal model has the lower BIC;
//! * interval: the analytic variance of ETS(A,A,A) (Hyndman et al.), with the
//!   error variance SSE / (n - number of smoothing parameters).

use std::cell::RefCell;
use std::rc::Rc;

use crate::formatter::dates::{date_to_serial_number, excel_date_parts};

/// Excel's largest season: the hours of a year.
pub const MAX_SEASON: usize = 8760;
/// Points used to look for a season; older ones do not change the answer enough
/// to be worth their time.
const DETECT_POINTS: usize = 20_000;
/// Steps past the last point that are still worth forecasting.
pub const MAX_HORIZON: f64 = 1_000_000.0;
const LOW: f64 = 0.001;
const HIGH: f64 = 0.999;

/// Why a series cannot be forecast. All are #NUM! in a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EtsError {
    /// Fewer than three different points in time.
    TooFewPoints,
    /// The points in time are not on a constant step.
    NoStep,
    /// More than 30% of the points are missing.
    TooManyMissing,
    /// The season is not shorter than half of the history.
    SeasonTooLong,
}

/// Points in time at a constant step: `start + i * step`, or every `step`
/// months for dates on the same day of the month (or on its last day).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Timeline {
    Even { start: f64, step: f64 },
    Months { year: i32, month: i32, day: u32, last_day: bool, step: i32 },
}

fn days_in_month(year: i32, month: i32) -> u32 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// (year, month 1..=12, day) of a whole serial number that is a real date.
fn date_of(serial: f64) -> Option<(i32, i32, u32)> {
    if serial.fract() != 0.0 || !(1.0..3e6).contains(&serial) {
        return None;
    }
    let d = excel_date_parts(serial as i64).ok()?;
    (d.day() > 0).then(|| (d.year(), d.month() as i32, d.day()))
}

fn gcd(a: i32, b: i32) -> i32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

impl Timeline {
    /// Finds the step of points in ascending order without duplicates.
    pub fn detect(times: &[f64]) -> Result<Timeline, EtsError> {
        if times.len() < 3 {
            return Err(EtsError::TooFewPoints);
        }
        if let Some(months) = Self::months(times) {
            return Ok(months);
        }
        let start = times[0];
        let step = times.windows(2).map(|w| w[1] - w[0]).fold(f64::INFINITY, f64::min);
        if !(step > 0.0 && step.is_finite()) {
            return Err(EtsError::NoStep);
        }
        // Measure the step over the whole history, so that rounding in times
        // such as 1/24 of a day does not add up.
        let count = ((times[times.len() - 1] - start) / step).round();
        let step = (times[times.len() - 1] - start) / count;
        let even = times.iter().all(|t| {
            let i = (t - start) / step;
            (i - i.round()).abs() < 1e-3
        });
        if even { Ok(Timeline::Even { start, step }) } else { Err(EtsError::NoStep) }
    }

    fn months(times: &[f64]) -> Option<Timeline> {
        if times.windows(2).any(|w| w[1] - w[0] < 28.0) {
            return None;
        }
        let first = date_of(times[0])?;
        let (mut same_day, mut last_day, mut step) = (true, true, 0);
        for t in times {
            let (y, m, d) = date_of(*t)?;
            same_day &= d == first.2;
            last_day &= d == days_in_month(y, m);
            if !same_day && !last_day {
                return None;
            }
            step = gcd((y - first.0) * 12 + m - first.1, step);
        }
        Some(Timeline::Months { year: first.0, month: first.1, day: first.2, last_day: last_day && !same_day, step })
    }

    /// The point in time at a whole number of steps from the start.
    pub fn at(&self, index: i64) -> Option<f64> {
        match *self {
            Timeline::Even { start, step } => Some(start + index as f64 * step),
            Timeline::Months { year, month, day, last_day, step } => {
                let m = i64::from(year) * 12 + i64::from(month) - 1 + index.checked_mul(i64::from(step))?;
                let (y, m) = (i32::try_from(m.div_euclid(12)).ok()?, m.rem_euclid(12) as i32 + 1);
                if !(1..=9999).contains(&y) {
                    return None;
                }
                let last = days_in_month(y, m);
                let d = if last_day { last } else { day.min(last) };
                date_to_serial_number(d, m as u32, y).ok().map(f64::from)
            }
        }
    }

    /// Steps from the start to `t`; between two points, the fraction of the way.
    pub fn position(&self, t: f64) -> Option<f64> {
        match *self {
            Timeline::Even { start, step } => {
                let i = (t - start) / step;
                Some(if (i - i.round()).abs() < 1e-3 { i.round() } else { i })
            }
            Timeline::Months { year, month, step, .. } => {
                let (y, m, _) = date_of(t.floor())?;
                let mut i = i64::from(((y - year) * 12 + m - month).div_euclid(step));
                if self.at(i)? > t {
                    i -= 1;
                }
                let (a, b) = (self.at(i)?, self.at(i + 1)?);
                Some(i as f64 + (t - a) / (b - a))
            }
        }
    }

    /// The step as FORECAST.ETS.STAT reports it: in time units, or in months.
    pub fn step(&self) -> f64 {
        match *self {
            Timeline::Even { step, .. } => step,
            Timeline::Months { step, .. } => f64::from(step),
        }
    }
}

/// What to do with several values at the same point in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Aggregation {
    Average,
    Count,
    Max,
    Median,
    Min,
    Sum,
}

impl Aggregation {
    fn apply(self, v: &mut [f64]) -> f64 {
        let n = v.len() as f64;
        match self {
            _ if v.is_empty() => 0.0,
            Aggregation::Average => v.iter().sum::<f64>() / n,
            Aggregation::Count => n,
            Aggregation::Max => v.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            Aggregation::Min => v.iter().copied().fold(f64::INFINITY, f64::min),
            Aggregation::Sum => v.iter().sum(),
            Aggregation::Median => {
                v.sort_by(f64::total_cmp);
                let h = v.len() / 2;
                if v.len() % 2 == 1 { v[h] } else { (v[h - 1] + v[h]) / 2.0 }
            }
        }
    }
}

/// History on a constant step, without gaps.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub timeline: Timeline,
    pub values: Vec<f64>,
    /// How many of `values` were missing and filled in.
    pub filled: usize,
}

impl Series {
    /// Sorts, aggregates and completes a history. A pair with a blank or text
    /// on either side counts as missing. `interpolate`: gaps get the straight
    /// line between their neighbors (their average, for a gap of one), else 0.
    pub fn new(values: &[Option<f64>], times: &[Option<f64>], interpolate: bool, aggregation: Aggregation) -> Result<Series, EtsError> {
        let mut pairs: Vec<(f64, f64)> = times.iter().zip(values).filter_map(|(t, v)| Some(((*t)?, (*v)?))).collect();
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut points: Vec<(f64, f64)> = Vec::with_capacity(pairs.len());
        let mut group = Vec::new();
        for (i, (t, v)) in pairs.iter().enumerate() {
            group.push(*v);
            if pairs.get(i + 1).map_or(true, |next| next.0 != *t) {
                points.push((*t, aggregation.apply(&mut group)));
                group.clear();
            }
        }
        let times: Vec<f64> = points.iter().map(|p| p.0).collect();
        let timeline = Timeline::detect(&times)?;
        let mut values: Vec<f64> = Vec::with_capacity(points.len());
        let last = timeline.position(times[times.len() - 1]).ok_or(EtsError::NoStep)?.round();
        let total = last + 1.0;
        let missing = total - points.len() as f64;
        if missing > total * 0.3 {
            return Err(EtsError::TooManyMissing);
        }
        for (t, v) in points {
            let at = timeline.position(t).ok_or(EtsError::NoStep)?.round() as usize;
            if at < values.len() {
                return Err(EtsError::NoStep);
            }
            let from = values.len();
            let before = values.last().copied().unwrap_or(v);
            let gap = (at - from + 1) as f64;
            for i in from..at {
                values.push(if interpolate { before + (v - before) * (i - from + 1) as f64 / gap } else { 0.0 });
            }
            values.push(v);
        }
        Ok(Series { timeline, values, filled: missing.max(0.0) as usize })
    }
}

/// Start of the recursions: level and trend before the first point, season.
struct Start {
    level: f64,
    trend: f64,
    season: Vec<f64>,
}

/// Least-squares line through `y` at 0, 1, 2…: (value at 0, slope).
fn line(y: &[f64]) -> (f64, f64) {
    let n = y.len() as f64;
    let (mx, my) = ((n - 1.0) / 2.0, y.iter().sum::<f64>() / n);
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for (i, v) in y.iter().enumerate() {
        let dx = i as f64 - mx;
        sxy += dx * (v - my);
        sxx += dx * dx;
    }
    let slope = if sxx > 0.0 { sxy / sxx } else { 0.0 };
    (my - slope * mx, slope)
}

fn start(y: &[f64], m: usize) -> Start {
    if m <= 1 {
        let (at0, trend) = line(&y[..y.len().min(10)]);
        return Start { level: at0 - trend, trend, season: Vec::new() };
    }
    let mean = |v: &[f64]| v.iter().sum::<f64>() / m as f64;
    let (first, second) = (mean(&y[..m]), mean(&y[m..2 * m]));
    let trend = (second - first) / m as f64;
    // The first season's mean is the level in its middle.
    let level = first - trend * ((m as f64 - 1.0) / 2.0 + 1.0);
    let on_line = |i: usize| level + trend * (i as f64 + 1.0);
    let season = (0..m).map(|i| ((y[i] - on_line(i)) + (y[i + m] - on_line(i + m))) / 2.0).collect();
    Start { level, trend, season }
}

/// A fitted model, after the last point of the history.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub alpha: f64,
    pub beta: f64,
    /// 0 without a season.
    pub gamma: f64,
    /// Season length; 1: no season.
    pub period: usize,
    level: f64,
    trend: f64,
    /// The season, starting with the first step after the history.
    season: Vec<f64>,
    /// Sum of the squared one-step errors.
    pub sse: f64,
    pub count: usize,
    pub mase: f64,
    pub smape: f64,
    pub mae: f64,
    pub rmse: f64,
}

/// Runs the recursions, giving every one-step forecast to `each(value, forecast)`.
/// Leaves level and trend in the result and the season in `s`, by index mod m.
fn run(y: &[f64], st: &Start, s: &mut Vec<f64>, p: [f64; 3], mut each: impl FnMut(f64, f64)) -> (f64, f64) {
    let [alpha, beta, gamma] = p;
    let (mut level, mut trend) = (st.level, st.trend);
    s.clear();
    s.extend_from_slice(&st.season);
    let m = s.len();
    let mut k = 0;
    for v in y {
        let seasonal = if m > 0 { s[k] } else { 0.0 };
        let base = level + trend;
        let forecast = base + seasonal;
        let e = v - forecast;
        each(*v, forecast);
        level = base + alpha * e;
        trend += alpha * beta * e;
        if m > 0 {
            s[k] += gamma * (1.0 - alpha) * e;
            k += 1;
            if k == m {
                k = 0;
            }
        }
    }
    (level, trend)
}

/// Fits the model with a season of `period` (0 or 1: none).
pub fn fit(y: &[f64], period: usize) -> Result<Model, EtsError> {
    let m = period.max(1);
    if y.len() < 3 {
        return Err(EtsError::TooFewPoints);
    }
    if m > 1 && y.len() < 2 * m {
        return Err(EtsError::SeasonTooLong);
    }
    let st = start(y, m);
    let mut s = Vec::with_capacity(m);
    let mut cost = |p: [f64; 3]| {
        let mut sse = 0.0;
        run(y, &st, &mut s, p, |v, f| sse += (v - f) * (v - f));
        if sse.is_finite() { sse } else { f64::INFINITY }
    };
    const GRID: [f64; 5] = [LOW, 0.1, 0.3, 0.6, 0.9];
    let gammas: &[f64] = if m > 1 { &GRID } else { &[0.0] };
    let mut best = ([GRID[0], GRID[0], gammas[0]], f64::INFINITY);
    for &a in &GRID {
        for &b in &GRID {
            for &g in gammas {
                let c = cost([a, b, g]);
                if c < best.1 {
                    best = ([a, b, g], c);
                }
            }
        }
    }
    let mut width = 0.1;
    let mut rounds = 0;
    while width > 1e-4 && rounds < 200 {
        rounds += 1;
        let mut better = false;
        for i in 0..if m > 1 { 3 } else { 2 } {
            for d in [width, -width] {
                let mut p = best.0;
                p[i] = (p[i] + d).clamp(LOW, HIGH);
                let c = cost(p);
                if c < best.1 {
                    best = (p, c);
                    better = true;
                }
            }
        }
        if !better {
            width /= 2.0;
        }
    }

    let n = y.len() as f64;
    let (mut sse, mut abs, mut smape) = (0.0, 0.0, 0.0);
    let (level, trend) = run(y, &st, &mut s, best.0, |v, f| {
        let e = (v - f).abs();
        sse += e * e;
        abs += e;
        let size = (v.abs() + f.abs()) / 2.0;
        if size > 0.0 {
            smape += e / size;
        }
    });
    if m > 1 {
        s.rotate_left(y.len() % m);
    }
    // MASE compares with repeating the value one season (or one step) before.
    let naive = y.iter().skip(m).zip(y).map(|(b, a)| (b - a).abs()).sum::<f64>() / (y.len() - m) as f64;
    let mae = abs / n;
    let mase = if naive > 0.0 { mae / naive } else { 0.0 };
    let [alpha, beta, gamma] = best.0;
    Ok(Model { alpha, beta, gamma, period: m, level, trend, season: s, sse, count: y.len(), mase, smape: smape / n, mae, rmse: (sse / n).sqrt() })
}

impl Model {
    fn whole(&self, h: usize) -> f64 {
        // Step 0 is the end of the history itself: its smoothed value.
        let m = self.season.len();
        let seasonal = if m > 0 { self.season[(h + m - 1) % m] } else { 0.0 };
        self.level + h as f64 * self.trend + seasonal
    }

    /// The forecast `h` steps after the last point; between two steps, the
    /// straight line between their forecasts.
    pub fn forecast(&self, h: f64) -> f64 {
        let (h0, part) = (h.floor(), h.fract());
        let a = self.whole(h0 as usize);
        if part == 0.0 { a } else { a + (self.whole(h0 as usize + 1) - a) * part }
    }

    /// Standard error of the forecast `h` steps ahead: 0 at the last point.
    pub fn standard_error(&self, h: f64) -> f64 {
        let parameters = if self.period > 1 { 3 } else { 2 };
        let variance = self.sse / (self.count.saturating_sub(parameters)).max(1) as f64;
        let error = |steps: usize| {
            if steps == 0 {
                return 0.0;
            }
            let mut sum = 1.0;
            for j in 1..steps {
                let mut c = self.alpha + self.alpha * self.beta * j as f64;
                if self.period > 1 && j % self.period == 0 {
                    c += self.gamma * (1.0 - self.alpha);
                }
                sum += c * c;
            }
            (variance * sum).sqrt()
        };
        let (h0, part) = (h.floor() as usize, h.fract());
        let a = error(h0);
        if part == 0.0 { a } else { a + (error(h0 + 1) - a) * part }
    }

    /// Bayesian information criterion, to choose between season lengths.
    fn bic(&self, floor: f64) -> f64 {
        let n = self.count as f64;
        // Smoothing parameters, level and trend, and the seasonal values.
        let k = if self.period > 1 { self.period as f64 + 4.0 } else { 4.0 };
        n * (self.sse.max(floor) / n).ln() + k * n.ln()
    }
}

/// Season lengths worth trying, most likely first.
fn candidates(y: &[f64]) -> Vec<usize> {
    let y = &y[y.len().saturating_sub(DETECT_POINTS)..];
    let n = y.len();
    let (at0, slope) = line(y);
    let r: Vec<f64> = y.iter().enumerate().map(|(i, v)| v - at0 - slope * i as f64).collect();
    let total: f64 = r.iter().map(|v| v * v).sum();
    let size: f64 = y.iter().map(|v| v * v).sum();
    if total <= size * 1e-18 {
        return Vec::new();
    }
    let longest = (n / 2).min(MAX_SEASON);
    // One lag more on each side, to see whether a lag is a peak.
    let acf: Vec<f64> = (0..=(longest + 1).min(n - 1)).map(|k| r.iter().zip(&r[k..]).map(|(a, b)| a * b).sum::<f64>() / total).collect();
    let threshold = 1.645 / (n as f64).sqrt();
    let mut peaks: Vec<usize> = (2..=longest)
        .filter(|&k| acf[k] > threshold && acf[k] > acf[k - 1] && acf.get(k + 1).map_or(true, |next| acf[k] >= *next))
        .collect();
    peaks.sort_by(|a, b| acf[*b].total_cmp(&acf[*a]).then(a.cmp(b)));
    peaks.truncate(3);
    peaks
}

/// Fits with the season length found in the data (1: none).
pub fn fit_auto(y: &[f64]) -> Result<Model, EtsError> {
    let mut best = fit(y, 1)?;
    // Errors this small are rounding: they must not choose a season.
    let floor = (y.iter().map(|v| v * v).sum::<f64>() * 1e-18).max(f64::MIN_POSITIVE);
    for m in candidates(y) {
        if let Ok(model) = fit(y, m) {
            if model.bic(floor) < best.bic(floor) {
                best = model;
            }
        }
    }
    Ok(best)
}

/// What a FORECAST.ETS function is asked to fit.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub values: Vec<Option<f64>>,
    pub times: Vec<Option<f64>>,
    /// `None`: detect. 0 or 1: no season.
    pub period: Option<usize>,
    pub interpolate: bool,
    pub aggregation: Aggregation,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fitted {
    pub timeline: Timeline,
    pub model: Model,
}

impl Fitted {
    /// Steps from the end of the history to `target`; `None` before its end or
    /// too far away.
    pub fn horizon(&self, target: f64) -> Option<f64> {
        let h = self.timeline.position(target)? - (self.model.count as f64 - 1.0);
        (0.0..=MAX_HORIZON).contains(&h).then_some(h)
    }
}

type Outcome = Result<Rc<Fitted>, EtsError>;

thread_local! {
    /// The last few fits. A forecast sheet has hundreds of formulas over the
    /// same history; the fit depends on nothing but what is in the key.
    static RECENT: RefCell<Vec<(Request, i32, Outcome)>> = const { RefCell::new(Vec::new()) };
}

/// Prepares and fits, or returns the same fit made just before.
pub fn fitted(request: Request) -> Outcome {
    // The date system decides which numbers are the same day of a month.
    let system = date_to_serial_number(1, 1, 2000).unwrap_or(0);
    let known = RECENT.with(|r| r.borrow().iter().find(|(k, d, _)| *d == system && *k == request).map(|(_, _, o)| o.clone()));
    if let Some(outcome) = known {
        return outcome;
    }
    let outcome = Series::new(&request.values, &request.times, request.interpolate, request.aggregation).and_then(|series| {
        let model = match request.period {
            None => fit_auto(&series.values),
            Some(m) => fit(&series.values, m),
        }?;
        Ok(Rc::new(Fitted { timeline: series.timeline, model }))
    });
    RECENT.with(|r| {
        let mut r = r.borrow_mut();
        if r.len() >= 4 {
            drop(r.remove(0));
        }
        r.push((request, system, outcome.clone()));
    });
    outcome
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod test {
    use super::*;

    fn close(a: f64, b: f64, tolerance: f64) {
        assert!((a - b).abs() <= tolerance, "{a} is not within {tolerance} of {b}");
    }

    /// Repeatable noise in -1..1.
    fn noise(n: usize) -> Vec<f64> {
        let mut x: u64 = 12345;
        (0..n)
            .map(|_| {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (x >> 33) as f64 / (1u64 << 30) as f64 - 1.0
            })
            .collect()
    }

    #[test]
    fn a_straight_line_goes_on() {
        let y: Vec<f64> = (0..12).map(|i| 5.0 + 3.0 * f64::from(i)).collect();
        let m = fit_auto(&y).unwrap();
        assert_eq!(m.period, 1);
        close(m.forecast(1.0), 41.0, 1e-9);
        close(m.forecast(5.0), 53.0, 1e-9);
        close(m.forecast(1.5), 42.5, 1e-9);
        close(m.standard_error(5.0), 0.0, 1e-6);
    }

    #[test]
    fn trend_and_season_are_found_and_continued() {
        let shape = [10.0, -4.0, -9.0, 3.0];
        let value = |i: usize| 100.0 + 2.0 * i as f64 + shape[i % 4];
        let y: Vec<f64> = (0..22).map(value).collect();
        let m = fit_auto(&y).unwrap();
        assert_eq!(m.period, 4);
        for h in 1..=9 {
            close(m.forecast(h as f64), value(21 + h), 1e-6);
        }
    }

    #[test]
    fn a_noisy_monthly_season_is_found_and_noise_has_none() {
        let e = noise(72);
        let y: Vec<f64> = (0..72).map(|i| 200.0 + 1.5 * i as f64 + 30.0 * (i as f64 * std::f64::consts::TAU / 12.0).sin() + 4.0 * e[i]).collect();
        let m = fit_auto(&y).unwrap();
        assert_eq!(m.period, 12);
        for h in 1..=12 {
            let i = (71 + h) as f64;
            close(m.forecast(h as f64), 200.0 + 1.5 * i + 30.0 * (i * std::f64::consts::TAU / 12.0).sin(), 12.0);
        }
        assert!(m.standard_error(12.0) > m.standard_error(1.0));
        assert!(m.standard_error(1.0) > 0.0);
        assert_eq!(fit_auto(&noise(60)).unwrap().period, 1);
    }

    #[test]
    fn the_first_standard_error_is_that_of_the_residuals() {
        let m = fit(&noise(40), 1).unwrap();
        close(m.standard_error(1.0), (m.sse / 38.0).sqrt(), 1e-12);
        let c1 = m.alpha + m.alpha * m.beta;
        close(m.standard_error(2.0), (m.sse / 38.0 * (1.0 + c1 * c1)).sqrt(), 1e-12);
        close(m.rmse, (m.sse / 40.0).sqrt(), 1e-12);
    }

    #[test]
    fn gaps_duplicates_and_order() {
        let t = [5.0, 1.0, 2.0, 4.0, 4.0, 6.0, 7.0].map(Some);
        let v = [50.0, 10.0, 20.0, 30.0, 50.0, 60.0, 70.0].map(Some);
        let s = Series::new(&v, &t, true, Aggregation::Average).unwrap();
        assert_eq!(s.values, vec![10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0]);
        assert_eq!(s.filled, 1);
        let zero = Series::new(&v, &t, false, Aggregation::Sum).unwrap();
        assert_eq!(zero.values, vec![10.0, 20.0, 0.0, 80.0, 50.0, 60.0, 70.0]);
        // 1, 2, 9, 10: 6 of 10 are missing.
        let far = [1.0, 2.0, 9.0, 10.0].map(Some);
        assert_eq!(Series::new(&far, &far, true, Aggregation::Average), Err(EtsError::TooManyMissing));
        let uneven = [1.0, 2.0, 3.3, 4.4].map(Some);
        assert_eq!(Series::new(&uneven, &uneven, true, Aggregation::Average).map(|s| s.values.len()), Err(EtsError::NoStep));
        assert_eq!(Timeline::detect(&[1.0, 2.0]), Err(EtsError::TooFewPoints));
    }

    #[test]
    fn months_are_a_constant_step() {
        // The first of January to April 2024, and the last of each.
        let first = [45292.0, 45323.0, 45352.0, 45383.0];
        let t = Timeline::detect(&first).unwrap();
        assert_eq!(t.step(), 1.0);
        assert_eq!(t.at(4), Some(45413.0));
        assert_eq!(t.position(45413.0), Some(4.0));
        assert_eq!(t.position(45444.0), Some(5.0));
        close(t.position(45428.5).unwrap(), 4.5, 1e-9);
        let last = [45322.0, 45351.0, 45382.0, 45412.0];
        let t = Timeline::detect(&last).unwrap();
        assert_eq!(t.at(4), Some(45443.0));
        assert_eq!(t.position(45443.0), Some(4.0));
        // Quarters with one missing: still every three months.
        let quarters = [45292.0, 45383.0, 45474.0, 45658.0];
        assert_eq!(Timeline::detect(&quarters).unwrap().step(), 3.0);
        // Hours keep their step in spite of rounding.
        let hours: Vec<f64> = (0..500).map(|i| 45292.0 + f64::from(i) / 24.0).collect();
        assert_eq!(Timeline::detect(&hours).unwrap().position(45292.0 + 600.0 / 24.0), Some(600.0));
    }

    #[test]
    fn a_season_needs_two_rounds() {
        assert_eq!(fit(&noise(20), 11), Err(EtsError::SeasonTooLong));
        assert!(fit(&noise(20), 10).is_ok());
    }

    #[test]
    fn the_same_request_gives_the_same_fit() {
        let request = |last: f64| Request {
            values: [1.0, 2.0, 4.0, 5.0, last].map(Some).to_vec(),
            times: [1.0, 2.0, 3.0, 4.0, 5.0].map(Some).to_vec(),
            period: None,
            interpolate: true,
            aggregation: Aggregation::Average,
        };
        let a = fitted(request(7.0)).unwrap();
        assert!(Rc::ptr_eq(&a, &fitted(request(7.0)).unwrap()));
        assert!(!Rc::ptr_eq(&a, &fitted(request(8.0)).unwrap()));
        assert_eq!(a.horizon(4.0), None);
        assert_eq!(a.horizon(5.0), Some(0.0));
        assert_eq!(a.horizon(7.0), Some(2.0));
        assert_eq!(a.horizon(1e12), None);
    }
}
