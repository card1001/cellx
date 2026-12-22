//! The mathematics of 해 찾기 (Solver), without any spreadsheet in it.
//!
//! * [`solve_mip`] — linear programs by a two-phase simplex method, with branch
//!   and bound for integer variables. Its `Optimal`, `Infeasible` and
//!   `Unbounded` are conclusions about the linear model it was given.
//! * [`solve_nlp`] — smooth nonlinear problems by an augmented Lagrangian with a
//!   bound-constrained quasi-Newton (BFGS) search and finite differences, from
//!   one or more starting points. It finds local optima only and says so.
//!
//! Both always minimise, and both stop at the limits of [`Control`].

use std::time::Instant;

use crate::error::CellxError;

pub const INT_TOL: f64 = 1e-6;
const EPS: f64 = 1e-9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Halt {
    Time,
    Iterations,
    Cancelled,
}

/// Why a search ended before its own end.
#[derive(Debug)]
pub enum Stop {
    Halt(Halt),
    Failed(CellxError),
}

impl From<Halt> for Stop {
    fn from(h: Halt) -> Self {
        Stop::Halt(h)
    }
}

/// Iteration and time limits, cancelling and progress.
pub struct Control<'a> {
    pub deadline: Instant,
    pub max_iterations: u64,
    pub iterations: u64,
    pub cancelled: &'a dyn Fn() -> bool,
    pub report: &'a dyn Fn(u64),
}

impl Control<'_> {
    pub fn check(&self) -> Result<(), Halt> {
        if (self.cancelled)() {
            Err(Halt::Cancelled)
        } else if Instant::now() >= self.deadline {
            Err(Halt::Time)
        } else {
            Ok(())
        }
    }

    /// Counts one iteration.
    pub fn step(&mut self) -> Result<(), Halt> {
        self.check()?;
        if self.iterations >= self.max_iterations {
            return Err(Halt::Iterations);
        }
        self.iterations += 1;
        (self.report)(self.iterations);
        Ok(())
    }
}

// ---------------------------------------------------------------- linear

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rel {
    Le,
    Ge,
    Eq,
}

#[derive(Debug, Clone)]
pub struct Row {
    pub a: Vec<f64>,
    pub rel: Rel,
    pub b: f64,
}

/// Minimise `c·x` subject to `rows` and `lb <= x <= ub` (either may be infinite).
#[derive(Debug, Clone, Default)]
pub struct Lp {
    pub c: Vec<f64>,
    pub rows: Vec<Row>,
    pub lb: Vec<f64>,
    pub ub: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LpEnd {
    Optimal(Vec<f64>),
    Infeasible,
    Unbounded,
    /// Rounding errors got out of hand: nothing can be concluded.
    Numerical,
}

/// How a variable of the problem maps to columns that are >= 0.
enum Map {
    Fixed(f64),
    /// x = bound + sign · column
    Shift(usize, f64, f64),
    /// x = column − next column
    Free(usize),
}

struct Tableau {
    m: usize,
    /// Columns, the right-hand side being the last.
    w: usize,
    t: Vec<f64>,
    cost: Vec<f64>,
    basis: Vec<usize>,
}

impl Tableau {
    fn pivot(&mut self, r: usize, c: usize) {
        let w = self.w;
        let p = self.t[r * w + c];
        for v in &mut self.t[r * w..(r + 1) * w] {
            *v /= p;
        }
        self.t[r * w + c] = 1.0;
        let row = self.t[r * w..(r + 1) * w].to_vec();
        let clear = |line: &mut [f64]| {
            let k = line[c];
            if k != 0.0 {
                for (v, p) in line.iter_mut().zip(&row) {
                    *v -= k * p;
                }
                line[c] = 0.0;
            }
        };
        for i in 0..self.m {
            if i != r {
                clear(&mut self.t[i * w..(i + 1) * w]);
            }
        }
        clear(&mut self.cost);
        self.basis[r] = c;
    }

    /// Runs the simplex method on the current cost row, entering only the
    /// first `usable` columns. `false`: unbounded.
    fn run(&mut self, usable: usize, ctl: &mut Control) -> Result<bool, Halt> {
        let rhs = self.w - 1;
        // The steepest column is quick but can cycle on degenerate vertices:
        // after a while without progress Bland's rule takes over, which cannot.
        let mut stuck = 0;
        loop {
            let bland = stuck > 30;
            let mut enter = None;
            let mut most = -EPS;
            for j in 0..usable {
                if self.cost[j] < most {
                    enter = Some(j);
                    if bland {
                        break;
                    }
                    most = self.cost[j];
                }
            }
            let Some(c) = enter else { return Ok(true) };
            ctl.step()?;
            let mut leave: Option<(usize, f64)> = None;
            for i in 0..self.m {
                let a = self.t[i * self.w + c];
                if a <= EPS {
                    continue;
                }
                let ratio = self.t[i * self.w + rhs].max(0.0) / a;
                let better = match leave {
                    None => true,
                    Some((l, best)) => {
                        if (ratio - best).abs() <= 1e-12 * (1.0 + best) {
                            if bland { self.basis[i] < self.basis[l] } else { a > self.t[l * self.w + c] }
                        } else {
                            ratio < best
                        }
                    }
                };
                if better {
                    leave = Some((i, ratio));
                }
            }
            let Some((r, ratio)) = leave else { return Ok(false) };
            stuck = if ratio > 1e-12 { 0 } else { stuck + 1 };
            self.pivot(r, c);
        }
    }
}

pub fn solve_lp(lp: &Lp, ctl: &mut Control) -> Result<LpEnd, Halt> {
    let n = lp.c.len();
    let mut maps = Vec::with_capacity(n);
    let mut cols = 0;
    // Upper bounds of shifted columns become rows of their own.
    let mut spans: Vec<(usize, f64)> = Vec::new();
    for j in 0..n {
        let (lo, hi) = (lp.lb[j], lp.ub[j]);
        if lo > hi + EPS * (1.0 + hi.abs()) {
            return Ok(LpEnd::Infeasible);
        }
        maps.push(if lo.is_finite() && hi - lo <= 1e-12 * (1.0 + lo.abs()) {
            Map::Fixed(lo)
        } else if lo.is_finite() {
            if hi.is_finite() {
                spans.push((cols, hi - lo));
            }
            Map::Shift(cols, lo, 1.0)
        } else if hi.is_finite() {
            Map::Shift(cols, hi, -1.0)
        } else {
            Map::Free(cols)
        });
        cols += match maps[j] {
            Map::Fixed(_) => 0,
            Map::Shift(..) => 1,
            Map::Free(_) => 2,
        };
    }
    let spread = |a: &[f64]| -> (Vec<f64>, f64) {
        let mut out = vec![0.0; cols];
        let mut constant = 0.0;
        for (v, map) in a.iter().zip(&maps) {
            match map {
                Map::Fixed(x) => constant += v * x,
                Map::Shift(k, at, sign) => {
                    constant += v * at;
                    out[*k] = v * sign;
                }
                Map::Free(k) => {
                    out[*k] = *v;
                    out[*k + 1] = -v;
                }
            }
        }
        (out, constant)
    };
    let mut rows: Vec<(Vec<f64>, Rel, f64)> = Vec::new();
    for r in &lp.rows {
        let (a, constant) = spread(&r.a);
        let b = r.b - constant;
        let size = a.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        let whole = r.a.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        if size <= 1e-13 * whole || size == 0.0 {
            let tol = 1e-7 * (1.0 + r.b.abs().max(constant.abs()));
            let holds = match r.rel {
                Rel::Le => b >= -tol,
                Rel::Ge => b <= tol,
                Rel::Eq => b.abs() <= tol,
            };
            if !holds {
                return Ok(LpEnd::Infeasible);
            }
            continue;
        }
        rows.push((a.iter().map(|v| v / size).collect(), r.rel, b / size));
    }
    for (k, span) in spans {
        let mut a = vec![0.0; cols];
        a[k] = 1.0;
        rows.push((a, Rel::Le, span));
    }
    // Columns of very different sizes are brought to a common one as well.
    let scale: Vec<f64> = (0..cols)
        .map(|k| rows.iter().fold(0.0f64, |m, r| m.max(r.0[k].abs())))
        .map(|m| if m > 0.0 { 1.0 / m } else { 1.0 })
        .collect();
    let (mut cost, _) = spread(&lp.c);
    for k in 0..cols {
        cost[k] *= scale[k];
    }
    let cost_size = cost.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    if cost_size > 0.0 {
        cost.iter_mut().for_each(|v| *v /= cost_size);
    }
    let m = rows.len();
    for (a, rel, b) in &mut rows {
        a.iter_mut().zip(&scale).for_each(|(v, s)| *v *= s);
        if *b < 0.0 {
            a.iter_mut().for_each(|v| *v = -*v);
            *b = -*b;
            *rel = match rel {
                Rel::Le => Rel::Ge,
                Rel::Ge => Rel::Le,
                Rel::Eq => Rel::Eq,
            };
        }
    }
    let slacks = rows.iter().filter(|r| r.1 != Rel::Eq).count();
    let artificial = rows.iter().filter(|r| r.1 != Rel::Le).count();
    let usable = cols + slacks;
    let w = usable + artificial + 1;
    let mut tab = Tableau { m, w, t: vec![0.0; m * w], cost: vec![0.0; w], basis: vec![0; m] };
    let (mut slack, mut art) = (cols, usable);
    for (i, (a, rel, b)) in rows.iter().enumerate() {
        let line = &mut tab.t[i * w..(i + 1) * w];
        line[..cols].copy_from_slice(a);
        line[w - 1] = *b;
        if *rel != Rel::Eq {
            line[slack] = if *rel == Rel::Le { 1.0 } else { -1.0 };
            tab.basis[i] = slack;
            slack += 1;
        }
        if *rel != Rel::Le {
            line[art] = 1.0;
            tab.basis[i] = art;
            art += 1;
        }
    }
    if artificial > 0 {
        for i in 0..m {
            if tab.basis[i] >= usable {
                for j in (0..usable).chain([w - 1]) {
                    tab.cost[j] -= tab.t[i * w + j];
                }
            }
        }
        if !tab.run(usable, ctl)? {
            return Ok(LpEnd::Numerical);
        }
        let largest = rows.iter().fold(0.0f64, |m, r| m.max(r.2));
        if -tab.cost[w - 1] > 1e-8 * (1.0 + largest) {
            return Ok(LpEnd::Infeasible);
        }
        // Artificial columns still in the basis (at zero) leave it; a row
        // without any other column says nothing new and goes.
        for i in 0..m {
            if tab.basis[i] < usable {
                continue;
            }
            let line = &tab.t[i * w..i * w + usable];
            let (c, size) = line.iter().enumerate().fold((0, 0.0f64), |(k, s), (j, v)| if v.abs() > s { (j, v.abs()) } else { (k, s) });
            if size > 1e-9 {
                ctl.step()?;
                tab.pivot(i, c);
            } else {
                tab.t[i * w..(i + 1) * w].fill(0.0);
            }
        }
    }
    tab.cost.fill(0.0);
    tab.cost[..cols].copy_from_slice(&cost);
    for i in 0..m {
        let k = tab.cost[tab.basis[i]];
        if k != 0.0 {
            for j in 0..w {
                tab.cost[j] -= k * tab.t[i * w + j];
            }
        }
    }
    if !tab.run(usable, ctl)? {
        return Ok(LpEnd::Unbounded);
    }
    let mut y = vec![0.0; cols];
    for i in 0..m {
        if tab.basis[i] < cols {
            y[tab.basis[i]] = tab.t[i * w + w - 1].max(0.0) * scale[tab.basis[i]];
        }
    }
    let x: Vec<f64> = maps
        .iter()
        .enumerate()
        .map(|(j, map)| {
            match map {
                Map::Fixed(v) => *v,
                Map::Shift(k, at, sign) => at + sign * y[*k],
                Map::Free(k) => y[*k] - y[*k + 1],
            }
            .clamp(lp.lb[j], lp.ub[j].max(lp.lb[j]))
        })
        .collect();
    // The tableau gathers rounding errors: the answer is checked against the
    // rows as given.
    for r in &lp.rows {
        let mut sum = 0.0;
        let mut size = r.b.abs().max(1.0);
        for (a, x) in r.a.iter().zip(&x) {
            sum += a * x;
            size = size.max((a * x).abs());
        }
        let over = match r.rel {
            Rel::Le => sum - r.b,
            Rel::Ge => r.b - sum,
            Rel::Eq => (sum - r.b).abs(),
        };
        if over > 1e-6 * size {
            return Ok(LpEnd::Numerical);
        }
    }
    Ok(LpEnd::Optimal(x))
}

#[derive(Debug, Clone, PartialEq)]
pub enum MipEnd {
    Optimal,
    Infeasible,
    Unbounded,
    Numerical,
    Halted(Halt),
}

#[derive(Debug, Clone)]
pub struct MipResult {
    pub end: MipEnd,
    /// The best solution found that meets every constraint; it is proven
    /// optimal only when `end` says so.
    pub x: Option<Vec<f64>>,
    pub nodes: u64,
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// The integer variable farthest from a whole number.
fn most_fractional(x: &[f64], ints: &[bool]) -> Option<usize> {
    let mut pick = None;
    let mut most = INT_TOL;
    for (j, v) in x.iter().enumerate() {
        let off = (v - v.round()).abs();
        if ints[j] && off > most {
            most = off;
            pick = Some(j);
        }
    }
    pick
}

pub fn solve_mip(lp: &Lp, ints: &[bool], ctl: &mut Control) -> MipResult {
    let mut lp = lp.clone();
    for j in 0..ints.len() {
        if ints[j] {
            lp.lb[j] = (lp.lb[j] - INT_TOL).ceil();
            lp.ub[j] = (lp.ub[j] + INT_TOL).floor();
        }
    }
    let mut nodes = 0;
    let mut best: Option<(f64, Vec<f64>)> = None;
    let end = match branch(&lp, ints, ctl, &mut nodes, &mut best) {
        Err(h) => MipEnd::Halted(h),
        Ok(MipEnd::Unbounded) if ints.contains(&true) => {
            // Without the whole-number conditions it is unbounded. With them it
            // is either that or infeasible: any solution at all decides.
            best = None;
            let any = Lp { c: vec![0.0; lp.c.len()], ..lp.clone() };
            match branch(&any, ints, ctl, &mut nodes, &mut best) {
                Err(h) => MipEnd::Halted(h),
                Ok(MipEnd::Optimal) => MipEnd::Unbounded,
                Ok(other) => other,
            }
        }
        Ok(end) => end,
    };
    let x = if end == MipEnd::Unbounded { None } else { best.map(|b| b.1) };
    MipResult { end, x, nodes }
}

fn branch(lp: &Lp, ints: &[bool], ctl: &mut Control, nodes: &mut u64, best: &mut Option<(f64, Vec<f64>)>) -> Result<MipEnd, Halt> {
    let whole = |v: f64| v == v.round();
    // Every solution then costs a whole number, which cuts branches sooner.
    let whole_cost = lp.c.iter().zip(ints).all(|(c, int)| *c == 0.0 || (*int && whole(*c)));
    let mut stack = vec![(lp.lb.clone(), lp.ub.clone(), f64::NEG_INFINITY)];
    let mut unsure = false;
    let beaten = |bound: f64, best: &Option<(f64, Vec<f64>)>| best.as_ref().is_some_and(|(b, _)| bound >= b - 1e-9 * (1.0 + b.abs()));
    while let Some((lb, ub, bound)) = stack.pop() {
        if beaten(bound, best) {
            continue;
        }
        ctl.check()?;
        *nodes += 1;
        let node = Lp { c: lp.c.clone(), rows: lp.rows.clone(), lb, ub };
        let x = match solve_lp(&node, ctl)? {
            LpEnd::Optimal(x) => x,
            LpEnd::Infeasible => continue,
            LpEnd::Unbounded => return Ok(MipEnd::Unbounded),
            LpEnd::Numerical => {
                unsure = true;
                continue;
            }
        };
        let mut bound = dot(&lp.c, &x);
        if whole_cost {
            bound = (bound - 1e-6 * (1.0 + bound.abs() * 1e-6)).ceil();
        }
        if beaten(bound, best) {
            continue;
        }
        let Some(j) = most_fractional(&x, ints) else {
            // Whole numbers exactly, the other variables worked out for them.
            let mut fixed = node.clone();
            let mut rounded = x.clone();
            for k in (0..x.len()).filter(|k| ints[*k]) {
                rounded[k] = x[k].round();
                fixed.lb[k] = rounded[k];
                fixed.ub[k] = rounded[k];
            }
            let x = match solve_lp(&fixed, ctl)? {
                LpEnd::Optimal(x) => x,
                _ => {
                    // Whole only within the tolerance: not a solution to rely on.
                    unsure = true;
                    continue;
                }
            };
            let cost = dot(&lp.c, &x);
            if best.as_ref().is_none_or(|(b, _)| cost < *b) {
                *best = Some((cost, x));
            }
            continue;
        };
        let (mut down, mut up) = (node.ub.clone(), node.lb.clone());
        down[j] = x[j].floor();
        up[j] = x[j].floor() + 1.0;
        let low = (node.lb, down, bound);
        let high = (up, node.ub, bound);
        // The nearer side is searched first (the stack takes the last).
        if x[j] - x[j].floor() > 0.5 {
            stack.extend([low, high]);
        } else {
            stack.extend([high, low]);
        }
    }
    Ok(if unsure {
        MipEnd::Numerical
    } else if best.is_some() {
        MipEnd::Optimal
    } else {
        MipEnd::Infeasible
    })
}

// ---------------------------------------------------------------- nonlinear

/// The problem at one point: the objective to minimise and the constraints as
/// `g <= 0` or `g = 0`. A formula error reads as NaN.
#[derive(Debug, Clone)]
pub struct Sample {
    pub f: f64,
    pub g: Vec<f64>,
    /// How far each constraint may be off and still count as met.
    pub tol: Vec<f64>,
}

impl Sample {
    fn finite(&self) -> bool {
        self.f.is_finite() && self.g.iter().all(|g| g.is_finite())
    }

    /// The worst violation, 1 being the most that is tolerated.
    pub fn violation(&self, eq: &[bool]) -> f64 {
        self.g.iter().zip(eq).zip(&self.tol).map(|((g, eq), tol)| if *eq { g.abs() } else { g.max(0.0) } / tol).fold(0.0, f64::max)
    }
}

pub type Eval<'e> = dyn FnMut(&[f64]) -> Result<Sample, Stop> + 'e;

pub struct NlpSpec<'a> {
    pub x0: &'a [f64],
    pub lb: &'a [f64],
    pub ub: &'a [f64],
    pub ints: &'a [bool],
    /// Which constraints are equations.
    pub eq: &'a [bool],
    /// Extra random starting points.
    pub starts: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NlpEnd {
    /// No better point nearby. Nothing is known about points farther away.
    Local,
    /// The search stopped improving without meeting the optimality conditions.
    Stalled,
    /// No point that meets the constraints was found, which proves nothing.
    NoFeasible,
    /// The objective keeps improving without end.
    Diverges,
    /// Formula errors at every starting point.
    Undefined,
    Halted(Halt),
}

#[derive(Debug)]
pub struct NlpResult {
    pub end: NlpEnd,
    pub x: Option<Vec<f64>>,
    pub nodes: u64,
}

/// A small fixed-seed generator: the same model always gives the same answer.
pub struct Rng(u64);

impl Rng {
    pub fn new() -> Self {
        Rng(0x9E37_79B9_7F4A_7C15)
    }

    /// Uniform in 0..1.
    pub fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A random point: anywhere between finite bounds, else around `x` within `reach`.
pub fn random_point(rng: &mut Rng, x: &[f64], lb: &[f64], ub: &[f64], reach: f64) -> Vec<f64> {
    (0..x.len())
        .map(|j| {
            let r = reach * x[j].abs().max(1.0);
            let lo = if lb[j].is_finite() { lb[j] } else { x[j].min(ub[j]) - r };
            let hi = if ub[j].is_finite() { ub[j] } else { x[j].max(lo) + r };
            lo + (hi - lo) * rng.next()
        })
        .collect()
}

enum Ended {
    Converged,
    Stalled,
    Diverges,
    Undefined,
}

/// One local search in scaled variables `z = x / s`.
struct Local<'a, 'e, 'c> {
    eval: &'a mut Eval<'e>,
    ctl: &'a mut Control<'c>,
    lb: &'a [f64],
    ub: &'a [f64],
    eq: &'a [bool],
    s: Vec<f64>,
    fs: f64,
    gs: Vec<f64>,
    lambda: Vec<f64>,
    mu: f64,
    /// The largest scaled violation the search may pass through.
    roam: f64,
    floor: f64,
    /// Best point meeting the constraints tightly, and one within the tolerance.
    best: Option<(Vec<f64>, f64)>,
    loose: Option<(Vec<f64>, f64)>,
}

/// Constraints are pushed this far below the tolerance.
const TIGHT: f64 = 1e-2;

impl Local<'_, '_, '_> {
    fn n(&self) -> usize {
        self.s.len()
    }

    fn project(&self, z: &mut [f64]) {
        for j in 0..z.len() {
            z[j] = z[j].clamp(self.lb[j] / self.s[j], self.ub[j] / self.s[j]);
        }
    }

    fn at(&mut self, z: &[f64]) -> Result<Sample, Stop> {
        self.ctl.check()?;
        let x: Vec<f64> = (0..z.len()).map(|j| (z[j] * self.s[j]).clamp(self.lb[j], self.ub[j])).collect();
        let y = (self.eval)(&x)?;
        if y.finite() {
            let v = y.violation(self.eq);
            let better = |old: &Option<(Vec<f64>, f64)>| old.as_ref().is_none_or(|(_, f)| y.f < *f);
            if v <= TIGHT && better(&self.best) {
                self.best = Some((x.clone(), y.f));
            }
            if v <= 1.0 && better(&self.loose) {
                self.loose = Some((x, y.f));
            }
        }
        Ok(y)
    }

    /// Violations in scaled units.
    fn off(&self, y: &Sample) -> f64 {
        (0..y.g.len()).map(|i| (if self.eq[i] { y.g[i].abs() } else { y.g[i].max(0.0) }) * self.gs[i]).fold(0.0, f64::max)
    }

    fn weights(&self, y: &Sample) -> Vec<f64> {
        (0..y.g.len())
            .map(|i| {
                let t = self.lambda[i] + self.mu * y.g[i] * self.gs[i];
                if self.eq[i] { t } else { t.max(0.0) }
            })
            .collect()
    }

    /// The augmented Lagrangian; infinite where the search must not go.
    fn merit(&self, y: &Sample) -> f64 {
        if !y.finite() || self.off(y) > self.roam {
            return f64::INFINITY;
        }
        let mut sum = y.f * self.fs;
        for i in 0..y.g.len() {
            let g = y.g[i] * self.gs[i];
            let l = self.lambda[i];
            sum += if self.eq[i] || l + self.mu * g > 0.0 { l * g + 0.5 * self.mu * g * g } else { -l * l / (2.0 * self.mu) };
        }
        sum
    }

    /// Slopes by finite differences, `reduce` turning a sample into numbers.
    /// Central differences inside the bounds, one-sided ones at them or next
    /// to a formula error.
    fn slopes(&mut self, z: &[f64], y: &Sample, reduce: &dyn Fn(&Sample) -> Vec<f64>) -> Result<Vec<Vec<f64>>, Stop> {
        let base = reduce(y);
        let mut out = Vec::with_capacity(z.len());
        for j in 0..z.len() {
            let (lo, hi) = (self.lb[j] / self.s[j], self.ub[j] / self.s[j]);
            let h = 1e-5 * z[j].abs().max(1.0);
            let mut side = |d: f64| -> Result<Option<Vec<f64>>, Stop> {
                if z[j] + d > hi || z[j] + d < lo {
                    return Ok(None);
                }
                let mut p = z.to_vec();
                p[j] += d;
                let y = self.at(&p)?;
                Ok(y.finite().then(|| reduce(&y)))
            };
            let (up, down) = (side(h)?, side(-h)?);
            out.push(match (up, down) {
                (Some(a), Some(b)) => a.iter().zip(&b).map(|(a, b)| (a - b) / (2.0 * h)).collect(),
                (None, None) => vec![0.0; base.len()],
                (up, down) => {
                    let (one, d) = if let Some(v) = up { (v, h) } else { (down.unwrap_or_default(), -h) };
                    match side(2.0 * d)? {
                        Some(two) => (0..base.len()).map(|i| (4.0 * one[i] - 3.0 * base[i] - two[i]) / (2.0 * d)).collect(),
                        None => (0..base.len()).map(|i| (one[i] - base[i]) / d).collect(),
                    }
                }
            });
        }
        Ok(out)
    }

    fn gradient(&mut self, z: &[f64], y: &Sample) -> Result<Vec<f64>, Stop> {
        let w = self.weights(y);
        let (fs, gs) = (self.fs, self.gs.clone());
        let reduce = move |y: &Sample| vec![fs * y.f + (0..w.len()).map(|i| w[i] * gs[i] * y.g[i]).sum::<f64>()];
        Ok(self.slopes(z, y, &reduce)?.into_iter().map(|v| v[0]).collect())
    }

    fn diverged(&self) -> bool {
        self.loose.as_ref().is_some_and(|(_, f)| *f < -self.floor)
    }

    /// Minimises the merit function between the bounds.
    fn descend(&mut self, z: &mut Vec<f64>, y: &mut Sample, tol: f64) -> Result<Ended, Stop> {
        let n = self.n();
        let mut l = self.merit(y);
        let mut g = self.gradient(z, y)?;
        let mut b = identity(n);
        let mut fresh = true;
        let mut idle = 0;
        for _ in 0..300 {
            self.ctl.step()?;
            let mut moved: Vec<f64> = (0..n).map(|j| z[j] - g[j]).collect();
            self.project(&mut moved);
            let gap = (0..n).map(|j| (moved[j] - z[j]).abs()).fold(0.0, f64::max);
            // Differences cannot tell slopes smaller than their own noise.
            let noise = 1e-10 * l.abs();
            if gap <= tol.max(noise) {
                return Ok(Ended::Converged);
            }
            let free: Vec<usize> = (0..n)
                .filter(|&j| {
                    let (lo, hi) = (self.lb[j] / self.s[j], self.ub[j] / self.s[j]);
                    !(hi <= lo || (z[j] <= lo && g[j] > 0.0) || (z[j] >= hi && g[j] < 0.0))
                })
                .collect();
            let mut d = vec![0.0; n];
            match newton(&b, &g, &free) {
                Some(step) => free.iter().zip(step).for_each(|(j, v)| d[*j] = v),
                None => {
                    b = identity(n);
                    fresh = true;
                    free.iter().for_each(|j| d[*j] = -g[*j]);
                }
            }
            if fresh {
                let size = d.iter().fold(0.0f64, |m, v| m.max(v.abs()));
                if size > 1.0 {
                    d.iter_mut().for_each(|v| *v /= size);
                }
            }
            let mut t = 1.0;
            let mut found: Option<(Vec<f64>, Sample, f64)> = None;
            for _ in 0..45 {
                let mut p: Vec<f64> = (0..n).map(|j| z[j] + t * d[j]).collect();
                self.project(&mut p);
                let slope: f64 = (0..n).map(|j| g[j] * (p[j] - z[j])).sum();
                let yp = self.at(&p)?;
                let lp = self.merit(&yp);
                if lp < l && lp <= l + 1e-4 * slope.min(0.0) {
                    found = Some((p, yp, lp));
                    break;
                }
                t *= 0.5;
            }
            let Some((mut p, mut yp, mut lp)) = found else {
                if !fresh {
                    b = identity(n);
                    fresh = true;
                    continue;
                }
                return Ok(if gap <= (100.0 * tol).max(1e-4) { Ended::Converged } else { Ended::Stalled });
            };
            // Longer steps while they pay: gets far from a poor start quickly,
            // and shows when there is no end to it.
            for _ in 0..100 {
                t *= 2.0;
                let mut q: Vec<f64> = (0..n).map(|j| z[j] + t * d[j]).collect();
                self.project(&mut q);
                if q == p {
                    break;
                }
                let yq = self.at(&q)?;
                let lq = self.merit(&yq);
                if !(lq < lp) {
                    break;
                }
                (p, yp, lp) = (q, yq, lq);
                if self.diverged() {
                    return Ok(Ended::Diverges);
                }
            }
            idle = if l - lp <= 1e-14 * (1.0 + l.abs()) { idle + 1 } else { 0 };
            let g2 = self.gradient(&p, &yp)?;
            let ds: Vec<f64> = (0..n).map(|j| p[j] - z[j]).collect();
            let dg: Vec<f64> = (0..n).map(|j| g2[j] - g[j]).collect();
            let curve = dot(&ds, &dg);
            if curve > 1e-12 * (dot(&ds, &ds) * dot(&dg, &dg)).sqrt() {
                if fresh {
                    let k = dot(&dg, &dg) / curve;
                    b = identity(n);
                    b.iter_mut().for_each(|v| *v *= k);
                    fresh = false;
                }
                let bs: Vec<f64> = (0..n).map(|i| dot(&b[i * n..(i + 1) * n], &ds)).collect();
                let sbs = dot(&ds, &bs);
                for i in 0..n {
                    for j in 0..n {
                        b[i * n + j] += dg[i] * dg[j] / curve - bs[i] * bs[j] / sbs;
                    }
                }
            }
            (*z, *y, l, g) = (p, yp, lp, g2);
            if idle >= 3 {
                return Ok(if gap <= (100.0 * tol).max(1e-4) { Ended::Converged } else { Ended::Stalled });
            }
        }
        Ok(Ended::Stalled)
    }

    fn run(&mut self, x: &[f64]) -> Result<Ended, Stop> {
        let mut z: Vec<f64> = x.iter().zip(&self.s).map(|(x, s)| x / s).collect();
        self.project(&mut z);
        let mut y = self.at(&z)?;
        if !y.finite() {
            return Ok(Ended::Undefined);
        }
        self.floor = 1e15 * (1.0 + y.f.abs());
        // Objective and constraints are brought to slopes of about 1.
        let all = |y: &Sample| std::iter::once(y.f).chain(y.g.iter().copied()).collect::<Vec<f64>>();
        let slopes = self.slopes(&z, &y, &all)?;
        let steepest = |k: usize| slopes.iter().map(|v| v[k].abs()).fold(0.0, f64::max);
        let unit = |v: f64| if v > 0.0 { 1.0 / v.clamp(1e-6, 1e12) } else { 1.0 };
        self.fs = unit(steepest(0)).min(1.0);
        self.gs = (0..y.g.len()).map(|i| unit(steepest(i + 1))).collect();
        self.roam = 10.0 * self.off(&y).max(1.0);
        if y.g.is_empty() {
            return self.descend(&mut z, &mut y, 1e-7);
        }
        let mut before = f64::INFINITY;
        let mut hopeless = 0;
        let mut stalled = 0;
        for round in 0..40 {
            let tol = (1e-2 * 0.1f64.powi(round)).max(1e-7);
            let ended = self.descend(&mut z, &mut y, tol)?;
            if let Ended::Diverges = ended {
                return Ok(ended);
            }
            // How far from a solution: violations, and multipliers of
            // constraints that do not bind.
            let gap = (0..y.g.len())
                .map(|i| {
                    let g = y.g[i] * self.gs[i];
                    if self.eq[i] { g.abs() } else { g.max(-self.lambda[i] / self.mu).abs() }
                })
                .fold(0.0, f64::max);
            self.lambda = self.weights(&y);
            let settled = matches!(ended, Ended::Converged);
            stalled = if settled { 0 } else { stalled + 1 };
            if y.violation(self.eq) <= TIGHT && gap <= 1e-6 && (tol <= 1e-7 || !settled) {
                if settled {
                    return Ok(Ended::Converged);
                }
                if stalled >= 4 {
                    return Ok(Ended::Stalled);
                }
            }
            if gap > 0.25 * before {
                hopeless = if gap > 0.99 * before && self.mu >= 1e8 { hopeless + 1 } else { 0 };
                if hopeless >= 4 {
                    return Ok(Ended::Stalled);
                }
                self.mu = (self.mu * 10.0).min(1e10);
            }
            before = gap;
        }
        Ok(Ended::Stalled)
    }
}

fn identity(n: usize) -> Vec<f64> {
    let mut b = vec![0.0; n * n];
    (0..n).for_each(|i| b[i * n + i] = 1.0);
    b
}

/// Solves `B d = −g` over the free variables by Cholesky; `None` when `B` is
/// not safely positive definite there.
fn newton(b: &[f64], g: &[f64], free: &[usize]) -> Option<Vec<f64>> {
    let (n, k) = (g.len(), free.len());
    let mut l = vec![0.0; k * k];
    for i in 0..k {
        for j in 0..=i {
            let mut v = b[free[i] * n + free[j]];
            for p in 0..j {
                v -= l[i * k + p] * l[j * k + p];
            }
            if i == j {
                if !(v > 1e-14 * b[free[i] * n + free[i]].abs()) {
                    return None;
                }
                l[i * k + i] = v.sqrt();
            } else {
                l[i * k + j] = v / l[j * k + j];
            }
        }
    }
    let mut d: Vec<f64> = free.iter().map(|j| -g[*j]).collect();
    for i in 0..k {
        for p in 0..i {
            d[i] -= l[i * k + p] * d[p];
        }
        d[i] /= l[i * k + i];
    }
    for i in (0..k).rev() {
        for p in i + 1..k {
            d[i] -= l[p * k + i] * d[p];
        }
        d[i] /= l[i * k + i];
    }
    d.iter().all(|v| v.is_finite()).then_some(d)
}

struct Found {
    end: NlpEnd,
    best: Option<(Vec<f64>, f64)>,
    halted: Option<Halt>,
}

/// Local searches from `x0` and other points, whole numbers left aside.
fn relaxed(eval: &mut Eval, spec: &NlpSpec, x0: &[f64], lb: &[f64], ub: &[f64], nudges: usize, starts: usize, ctl: &mut Control) -> Result<Found, CellxError> {
    let mut rng = Rng::new();
    let mut found = Found { end: NlpEnd::Undefined, best: None, halted: None };
    let mut within: Option<(Vec<f64>, f64)> = None;
    let s: Vec<f64> = x0.iter().map(|v| v.abs().max(1.0)).collect();
    for k in 0..1 + nudges + starts {
        // A start where every slope is zero (a saddle, a maximum) looks like
        // an answer: starting again close by tells.
        let x: Vec<f64> = if k == 0 {
            x0.to_vec()
        } else if k <= nudges {
            (0..x0.len()).map(|j| x0[j] + s[j] * (0.2 + 0.8 * rng.next()) * if k % 2 == 1 { 1.0 } else { -1.0 }).collect()
        } else {
            random_point(&mut rng, x0, lb, ub, if k % 2 == 0 { 10.0 } else { 100.0 })
        };
        let m = spec.eq.len();
        let mut one = Local {
            eval: &mut *eval,
            ctl: &mut *ctl,
            lb,
            ub,
            eq: spec.eq,
            s: s.clone(),
            fs: 1.0,
            gs: vec![1.0; m],
            lambda: vec![0.0; m],
            mu: 10.0,
            roam: f64::INFINITY,
            floor: f64::INFINITY,
            best: None,
            loose: None,
        };
        let ended = one.run(&x);
        let better = |a: &Option<(Vec<f64>, f64)>, f: f64| a.as_ref().is_none_or(|(_, b)| f < b - 1e-9 * (1.0 + b.abs()));
        let (tight, loose) = (one.best, one.loose);
        let improved = tight.as_ref().is_some_and(|(_, f)| better(&found.best, *f));
        // The best point so far, reached again and settled at.
        let same = match (&tight, &found.best) {
            (Some((_, f)), Some((_, b))) => *f <= b + 1e-6 * (1.0 + b.abs()),
            _ => false,
        };
        if improved {
            found.best = tight;
        }
        if loose.as_ref().is_some_and(|(_, f)| better(&within, *f)) {
            within = loose;
        }
        match ended {
            Ok(Ended::Diverges) => {
                found.end = NlpEnd::Diverges;
                return Ok(found);
            }
            Ok(Ended::Undefined) => {}
            Ok(Ended::Converged) if improved || same || found.end == NlpEnd::Undefined => found.end = NlpEnd::Local,
            Ok(Ended::Stalled) if improved || found.end == NlpEnd::Undefined => found.end = NlpEnd::Stalled,
            Ok(_) => {}
            Err(Stop::Halt(h)) => {
                found.halted = Some(h);
                break;
            }
            Err(Stop::Failed(e)) => return Err(e),
        }
    }
    if found.best.is_none() {
        found.best = within;
    }
    if found.best.is_none() && found.end != NlpEnd::Undefined {
        found.end = NlpEnd::NoFeasible;
    }
    Ok(found)
}

/// Fewer digits where that costs nothing: 3 rather than 2.9999998.
fn tidy(eval: &mut Eval, spec: &NlpSpec, best: &mut (Vec<f64>, f64)) -> Result<(), Stop> {
    for digits in [1e2, 1e3, 1e4, 1e5, 1e6, 1e7] {
        let x: Vec<f64> = (0..best.0.len())
            .map(|j| {
                let size = 10f64.powf(best.0[j].abs().max(1.0).log10().floor());
                (best.0[j] / size * digits).round() / digits * size
            })
            .enumerate()
            .map(|(j, v)| v.clamp(spec.lb[j], spec.ub[j]))
            .collect();
        let y = eval(&x)?;
        if y.finite() && y.violation(spec.eq) <= TIGHT && y.f <= best.1 + 1e-8 * (1.0 + best.1.abs()) {
            *best = (x, y.f);
            return Ok(());
        }
    }
    Ok(())
}

pub fn solve_nlp(eval: &mut Eval, spec: &NlpSpec, ctl: &mut Control) -> Result<NlpResult, CellxError> {
    let root = relaxed(eval, spec, spec.x0, spec.lb, spec.ub, 2, spec.starts, ctl)?;
    let mut nodes = 1;
    if !spec.ints.contains(&true) || matches!(root.end, NlpEnd::Diverges | NlpEnd::Undefined) {
        let mut best = root.best;
        if let Some(b) = &mut best {
            match tidy(eval, spec, b) {
                Err(Stop::Failed(e)) => return Err(e),
                // A few more recalculations; stopping here changes nothing.
                Err(Stop::Halt(_)) | Ok(()) => {}
            }
        }
        let x = best.map(|b| b.0);
        return Ok(match root.halted {
            Some(h) => NlpResult { end: NlpEnd::Halted(h), x, nodes },
            None if root.end == NlpEnd::Diverges => NlpResult { end: root.end, x: None, nodes },
            None => NlpResult { end: root.end, x, nodes },
        });
    }
    // Branch and bound over local optima: a branch may be cut although it holds
    // something better, so the result is never called optimal.
    let mut best: Option<(Vec<f64>, f64)> = None;
    let mut halted = root.halted;
    let mut stack: Vec<(Vec<f64>, Vec<f64>, Vec<f64>, f64)> = Vec::new();
    let mut open = root.best.map(|(x, f)| (x, f, spec.lb.to_vec(), spec.ub.to_vec()));
    let better = |f: f64, best: &Option<(Vec<f64>, f64)>| best.as_ref().is_none_or(|(_, b)| f < b - 1e-9 * (1.0 + b.abs()));
    while halted.is_none() {
        if let Some((x, f, lb, ub)) = open.take() {
            if better(f, &best) {
                // Rounded, with the other variables fitted to it.
                let (mut l, mut u) = (lb.clone(), ub.clone());
                for j in (0..x.len()).filter(|j| spec.ints[*j]) {
                    l[j] = x[j].round().clamp(lb[j], ub[j]);
                    u[j] = l[j];
                }
                nodes += 1;
                let near = relaxed(eval, spec, &x, &l, &u, 0, 0, ctl)?;
                halted = near.halted;
                if near.best.as_ref().is_some_and(|(_, f)| better(*f, &best)) {
                    best = near.best;
                }
                if let Some(j) = most_fractional(&x, spec.ints) {
                    let (mut down, mut up) = (ub.clone(), lb.clone());
                    down[j] = x[j].floor();
                    up[j] = x[j].floor() + 1.0;
                    let low = (lb, down, x.clone(), f);
                    let high = (up, ub, x.clone(), f);
                    if x[j] - x[j].floor() > 0.5 {
                        stack.extend([low, high]);
                    } else {
                        stack.extend([high, low]);
                    }
                }
            }
            continue;
        }
        let Some((lb, ub, from, bound)) = stack.pop() else { break };
        if !better(bound, &best) {
            continue;
        }
        nodes += 1;
        let from: Vec<f64> = (0..from.len()).map(|j| from[j].clamp(lb[j], ub[j])).collect();
        let node = relaxed(eval, spec, &from, &lb, &ub, 1, 0, ctl)?;
        halted = node.halted;
        open = node.best.map(|(x, f)| (x, f, lb, ub));
    }
    let end = match (halted, &best) {
        (Some(h), _) => NlpEnd::Halted(h),
        (None, Some(_)) => NlpEnd::Local,
        (None, None) => NlpEnd::NoFeasible,
    };
    Ok(NlpResult { end, x: best.map(|b| b.0), nodes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const INF: f64 = f64::INFINITY;

    fn with<T>(max: u64, f: impl FnOnce(&mut Control) -> T) -> T {
        let mut ctl = Control { deadline: Instant::now() + Duration::from_secs(120), max_iterations: max, iterations: 0, cancelled: &|| false, report: &|_| {} };
        f(&mut ctl)
    }

    fn row(a: &[f64], rel: Rel, b: f64) -> Row {
        Row { a: a.to_vec(), rel, b }
    }

    /// Minimise, all variables >= 0.
    fn lp(c: &[f64], rows: Vec<Row>) -> Lp {
        Lp { c: c.to_vec(), rows, lb: vec![0.0; c.len()], ub: vec![INF; c.len()] }
    }

    fn optimum(p: &Lp) -> (Vec<f64>, f64) {
        match with(100_000, |c| solve_lp(p, c)).unwrap() {
            LpEnd::Optimal(x) => {
                let cost = dot(&p.c, &x);
                (x, cost)
            }
            other => panic!("{other:?}"),
        }
    }

    fn near(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() <= tol, "{a} is not {b}");
    }

    #[test]
    fn product_mix() {
        // Hillier & Lieberman, Wyndor Glass: max 3x + 5y, optimum 36 at (2, 6).
        let p = lp(&[-3.0, -5.0], vec![row(&[1.0, 0.0], Rel::Le, 4.0), row(&[0.0, 2.0], Rel::Le, 12.0), row(&[3.0, 2.0], Rel::Le, 18.0)]);
        let (x, cost) = optimum(&p);
        near(cost, -36.0, 1e-9);
        near(x[0], 2.0, 1e-9);
        near(x[1], 6.0, 1e-9);
    }

    #[test]
    fn equations_free_and_upper_bounded_variables() {
        // min x + 2y + z, x + y + z = 10, x − y = −20, x free, y <= 12, z >= 1.
        // y = x + 20 and z = −10 − 2x >= 1, so x <= −8 by y <= 12: cost 30 + x.
        // z >= 1 gives x <= −5.5; y >= 0 gives x >= −20, cost 10.
        let mut p = lp(&[1.0, 2.0, 1.0], vec![row(&[1.0, 1.0, 1.0], Rel::Eq, 10.0), row(&[1.0, -1.0, 0.0], Rel::Eq, -20.0)]);
        p.lb = vec![-INF, 0.0, 1.0];
        p.ub = vec![INF, 12.0, INF];
        let (x, cost) = optimum(&p);
        near(cost, 10.0, 1e-8);
        near(x[0], -20.0, 1e-8);
        near(x[2], 30.0, 1e-8);
        // Only an upper bound: max x, x <= 7.
        let p = Lp { c: vec![-1.0], rows: vec![], lb: vec![-INF], ub: vec![7.0] };
        near(optimum(&p).0[0], 7.0, 1e-9);
    }

    #[test]
    fn infeasible_and_unbounded() {
        let p = lp(&[1.0, 1.0], vec![row(&[1.0, 1.0], Rel::Le, 1.0), row(&[1.0, 1.0], Rel::Ge, 3.0)]);
        assert_eq!(with(1000, |c| solve_lp(&p, c)).unwrap(), LpEnd::Infeasible);
        let p = lp(&[-1.0, -1.0], vec![row(&[1.0, -1.0], Rel::Le, 1.0)]);
        assert_eq!(with(1000, |c| solve_lp(&p, c)).unwrap(), LpEnd::Unbounded);
        // The same rows with a cost that is bounded.
        let p = lp(&[1.0, -1.0], vec![row(&[1.0, -1.0], Rel::Ge, 1.0)]);
        near(optimum(&p).1, 1.0, 1e-9);
    }

    #[test]
    fn degenerate_vertices_do_not_cycle() {
        // Beale's example, on which the plain steepest-column rule cycles: −1/20.
        let p = lp(
            &[-0.75, 150.0, -0.02, 6.0],
            vec![row(&[0.25, -60.0, -0.04, 9.0], Rel::Le, 0.0), row(&[0.5, -90.0, -0.02, 3.0], Rel::Le, 0.0), row(&[0.0, 0.0, 1.0, 0.0], Rel::Le, 1.0)],
        );
        near(optimum(&p).1, -0.05, 1e-9);
        // Redundant equations leave an artificial variable in the basis.
        let p = lp(&[1.0, 3.0], vec![row(&[1.0, 1.0], Rel::Eq, 4.0), row(&[2.0, 2.0], Rel::Eq, 8.0), row(&[1.0, 1.0], Rel::Le, 4.0)]);
        near(optimum(&p).1, 4.0, 1e-9);
    }

    #[test]
    fn klee_minty_cube() {
        // max 100x + 10y + z: optimum 10000.
        let p = lp(&[-100.0, -10.0, -1.0], vec![row(&[1.0, 0.0, 0.0], Rel::Le, 1.0), row(&[20.0, 1.0, 0.0], Rel::Le, 100.0), row(&[200.0, 20.0, 1.0], Rel::Le, 10000.0)]);
        near(optimum(&p).1, -10000.0, 1e-6);
    }

    /// Solves a 3×3 system by Cramer's rule.
    fn corner(m: &[&Row; 3]) -> Option<Vec<f64>> {
        let det = |c: [[f64; 3]; 3]| c[0][0] * (c[1][1] * c[2][2] - c[1][2] * c[2][1]) - c[0][1] * (c[1][0] * c[2][2] - c[1][2] * c[2][0]) + c[0][2] * (c[1][0] * c[2][1] - c[1][1] * c[2][0]);
        let whole = [0, 1, 2].map(|i| [0, 1, 2].map(|j| m[i].a[j]));
        let d = det(whole);
        (d.abs() > 1e-9).then(|| {
            (0..3)
                .map(|k| {
                    let mut c = whole;
                    (0..3).for_each(|i| c[i][k] = m[i].b);
                    det(c) / d
                })
                .collect()
        })
    }

    #[test]
    fn random_programs_match_their_best_corner() {
        let mut rng = Rng::new();
        let (mut solved, mut none) = (0, 0);
        for _ in 0..400 {
            let mut num = |lo: f64, hi: f64| (lo + (hi - lo + 1.0) * rng.next()).floor();
            let c: Vec<f64> = (0..3).map(|_| num(-9.0, 9.0)).collect();
            let rows: Vec<Row> = (0..4)
                .map(|_| {
                    let rel = [Rel::Le, Rel::Ge, Rel::Le, Rel::Eq][num(0.0, 3.0) as usize];
                    row(&[num(-5.0, 5.0), num(-5.0, 5.0), num(-5.0, 5.0)], rel, num(-10.0, 20.0))
                })
                .collect();
            let mut p = lp(&c, rows);
            p.ub = vec![10.0; 3];
            // Every corner of the box and the rows.
            let mut planes = p.rows.clone();
            for j in 0..3 {
                let mut a = vec![0.0; 3];
                a[j] = 1.0;
                planes.push(row(&a, Rel::Ge, 0.0));
                planes.push(row(&a, Rel::Le, 10.0));
            }
            let meets = |x: &[f64]| {
                planes.iter().all(|r| {
                    let d = dot(&r.a, x) - r.b;
                    match r.rel {
                        Rel::Le => d <= 1e-7,
                        Rel::Ge => d >= -1e-7,
                        Rel::Eq => d.abs() <= 1e-7,
                    }
                })
            };
            let mut least = INF;
            for i in 0..planes.len() {
                for j in 0..i {
                    for k in 0..j {
                        if let Some(x) = corner(&[&planes[i], &planes[j], &planes[k]]) {
                            if meets(&x) {
                                least = least.min(dot(&c, &x));
                            }
                        }
                    }
                }
            }
            match with(10_000, |ctl| solve_lp(&p, ctl)).unwrap() {
                LpEnd::Optimal(x) => {
                    assert!(meets(&x), "{p:?} {x:?}");
                    near(dot(&c, &x), least, 1e-6);
                    solved += 1;
                }
                LpEnd::Infeasible => {
                    assert_eq!(least, INF, "{p:?}");
                    none += 1;
                }
                other => panic!("{other:?} {p:?}"),
            }
        }
        assert!(solved > 50 && none > 50, "{solved} {none}");
    }

    #[test]
    fn knapsack_matches_every_combination() {
        let mut rng = Rng::new();
        for _ in 0..25 {
            let n = 12;
            let value: Vec<f64> = (0..n).map(|_| (1.0 + 40.0 * rng.next()).floor()).collect();
            let weight: Vec<f64> = (0..n).map(|_| (1.0 + 30.0 * rng.next()).floor()).collect();
            let room = (weight.iter().sum::<f64>() * 0.45).floor();
            let mut most = 0.0f64;
            for set in 0..1u32 << n {
                let pick = |v: &[f64]| (0..n).filter(|j| set >> j & 1 == 1).map(|j| v[j]).sum::<f64>();
                if pick(&weight) <= room {
                    most = most.max(pick(&value));
                }
            }
            let mut p = lp(&value.iter().map(|v| -v).collect::<Vec<_>>(), vec![row(&weight, Rel::Le, room)]);
            p.ub = vec![1.0; n];
            let r = with(1_000_000, |c| solve_mip(&p, &vec![true; n], c));
            assert_eq!(r.end, MipEnd::Optimal);
            let x = r.x.unwrap();
            assert!(x.iter().all(|v| *v == 0.0 || *v == 1.0), "{x:?}");
            near(-dot(&p.c, &x), most, 1e-9);
        }
    }

    #[test]
    fn whole_numbers_change_the_answer() {
        // max 5x + 4y: 6x + 4y <= 24, x + 2y <= 6. 21 at (3, 1.5); whole: 20 at (4, 0).
        let p = lp(&[-5.0, -4.0], vec![row(&[6.0, 4.0], Rel::Le, 24.0), row(&[1.0, 2.0], Rel::Le, 6.0)]);
        near(optimum(&p).1, -21.0, 1e-9);
        let r = with(10_000, |c| solve_mip(&p, &[true, true], c));
        assert_eq!((r.end, r.x), (MipEnd::Optimal, Some(vec![4.0, 0.0])));
        // One whole, one not: x = 3, y = 1.5 already is.
        let r = with(10_000, |c| solve_mip(&p, &[true, false], c));
        near(dot(&p.c, &r.x.unwrap()), -21.0, 1e-9);
        // 0.2 <= x <= 0.8 holds no whole number.
        let p = Lp { c: vec![1.0], rows: vec![], lb: vec![0.2], ub: vec![0.8] };
        assert_eq!(with(100, |c| solve_mip(&p, &[true], c)).end, MipEnd::Infeasible);
        let p = lp(&[-1.0, 0.0], vec![row(&[1.0, -1.0], Rel::Le, 0.5)]);
        assert_eq!(with(1000, |c| solve_mip(&p, &[true, true], c)).end, MipEnd::Unbounded);
    }

    #[test]
    fn limits_never_pass_for_an_optimum() {
        // 2x − 2y = 1 has no whole solution, and branching never ends.
        let p = lp(&[1.0, 0.0], vec![row(&[2.0, -2.0], Rel::Eq, 1.0)]);
        let r = with(500, |c| solve_mip(&p, &[true, true], c));
        assert_eq!((r.end, r.x), (MipEnd::Halted(Halt::Iterations), None));
        let stop = Control { deadline: Instant::now(), max_iterations: 9, iterations: 0, cancelled: &|| false, report: &|_| {} };
        let mut late = stop;
        assert_eq!(solve_mip(&p, &[true, true], &mut late).end, MipEnd::Halted(Halt::Time));
        let mut asked = Control { deadline: Instant::now() + Duration::from_secs(9), max_iterations: 9, iterations: 0, cancelled: &|| true, report: &|_| {} };
        assert_eq!(solve_mip(&p, &[true, true], &mut asked).end, MipEnd::Halted(Halt::Cancelled));
    }

    type Fun<'a> = &'a dyn Fn(&[f64]) -> (f64, Vec<f64>);

    fn nlp(fun: Fun, x0: &[f64], lb: &[f64], ub: &[f64], ints: &[bool], eq: &[bool], starts: usize) -> NlpResult {
        let mut eval = |x: &[f64]| {
            let (f, g) = fun(x);
            Ok(Sample { f, tol: vec![1e-6; g.len()], g })
        };
        with(1_000_000, |c| solve_nlp(&mut eval, &NlpSpec { x0, lb, ub, ints, eq, starts }, c)).unwrap()
    }

    #[test]
    fn curved_valley_without_constraints() {
        // Rosenbrock's function: 0 at (1, 1).
        let f = |x: &[f64]| (100.0 * (x[1] - x[0] * x[0]).powi(2) + (1.0 - x[0]).powi(2), vec![]);
        let r = nlp(&f, &[-1.2, 1.0], &[-INF; 2], &[INF; 2], &[false; 2], &[], 0);
        assert_eq!(r.end, NlpEnd::Local);
        let x = r.x.unwrap();
        near(x[0], 1.0, 1e-3);
        near(x[1], 1.0, 1e-3);
    }

    #[test]
    fn nonlinear_constraints() {
        // Hock & Schittkowski 71: 17.0140173 at (1, 4.743, 3.8211, 1.3794).
        let f = |x: &[f64]| {
            (
                x[0] * x[3] * (x[0] + x[1] + x[2]) + x[2],
                vec![25.0 - x[0] * x[1] * x[2] * x[3], x.iter().map(|v| v * v).sum::<f64>() - 40.0],
            )
        };
        let r = nlp(&f, &[1.0, 5.0, 5.0, 1.0], &[1.0; 4], &[5.0; 4], &[false; 4], &[false, true], 0);
        assert_eq!(r.end, NlpEnd::Local);
        let x = r.x.unwrap();
        near(f(&x).0, 17.0140173, 1e-4);
        near(x[1], 4.743, 1e-2);
    }

    #[test]
    fn a_flat_start_is_not_taken_for_an_answer() {
        // max xy with x + y <= 10 from (0, 0), where every slope is zero.
        let f = |x: &[f64]| (-x[0] * x[1], vec![x[0] + x[1] - 10.0]);
        let r = nlp(&f, &[0.0, 0.0], &[0.0; 2], &[INF; 2], &[false; 2], &[false], 0);
        let x = r.x.unwrap();
        near(x[0], 5.0, 1e-3);
        near(x[1], 5.0, 1e-3);
    }

    #[test]
    fn more_starting_points_leave_a_local_optimum() {
        // Minima near x = −2.35 (−68) and x = 2.6 or so, higher.
        let f = |x: &[f64]| (x[0].powi(4) - 12.0 * x[0] * x[0] + 5.0 * x[0], vec![]);
        let one = nlp(&f, &[2.0], &[-5.0], &[5.0], &[false], &[], 0).x.unwrap()[0];
        let many = nlp(&f, &[2.0], &[-5.0], &[5.0], &[false], &[], 20).x.unwrap()[0];
        assert!(many < -2.0, "{many}");
        assert!(f(&[many]).0 <= f(&[one]).0 + 1e-6);
    }

    #[test]
    fn no_end_and_no_feasible_point() {
        let f = |x: &[f64]| (-x[0] * x[0], vec![]);
        assert_eq!(nlp(&f, &[1.0], &[0.0], &[INF], &[false], &[], 0).end, NlpEnd::Diverges);
        let f = |x: &[f64]| (x[0], vec![x[0] * x[0] + 1.0]);
        let r = nlp(&f, &[1.0], &[-INF], &[INF], &[false], &[true], 0);
        assert_eq!((r.end, r.x), (NlpEnd::NoFeasible, None));
        let f = |_: &[f64]| (f64::NAN, vec![]);
        assert_eq!(nlp(&f, &[1.0], &[-INF], &[INF], &[false], &[], 3).end, NlpEnd::Undefined);
    }

    #[test]
    fn whole_numbers_in_a_nonlinear_model() {
        // min (x − 2.6)² + (y − 1.3)², x whole, x + y <= 3.5: x = 2 gives 0.36;
        // x = 3 gives 0.16 + (0.5 − 1.3)² = 0.8.
        let f = |x: &[f64]| ((x[0] - 2.6).powi(2) + (x[1] - 1.3).powi(2), vec![x[0] + x[1] - 3.5]);
        let r = nlp(&f, &[0.0, 0.0], &[0.0; 2], &[INF; 2], &[true, false], &[false], 0);
        assert_eq!(r.end, NlpEnd::Local);
        let x = r.x.unwrap();
        assert_eq!(x[0], 2.0);
        near(x[1], 1.3, 1e-3);
    }
}
