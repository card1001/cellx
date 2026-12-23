//! The tables of each analysis tool, in the layout of Excel's Analysis ToolPak.

use ironcalc_base::stats as dist;

use super::math::{least_squares, sum, Centered, Singular};
use super::{fail, Out, Table, Variable};
use crate::error::Result;
use crate::refs::LAST_ROW;

const DIV: &str = "#DIV/0!";

fn text(t: impl Into<String>) -> Out {
    Out::Text(t.into())
}

fn num(v: f64) -> Out {
    if v.is_finite() {
        Out::Num(v)
    } else {
        Out::Error(if v.is_nan() { "#NUM!" } else { DIV })
    }
}

fn divided(a: f64, b: f64) -> Out {
    if b == 0.0 {
        Out::Error(DIV)
    } else {
        num(a / b)
    }
}

impl Table {
    fn put(&mut self, row: i32, col: i32, v: Out) {
        self.cells.push((row, col, v));
    }

    fn row(&mut self, row: i32, cells: impl IntoIterator<Item = Out>) {
        for (c, v) in cells.into_iter().enumerate() {
            self.put(row, c as i32, v);
        }
    }

    fn header(&mut self, row: i32, cells: &[&str]) {
        for (c, v) in cells.iter().enumerate() {
            if !v.is_empty() {
                self.put(row, c as i32, text(*v));
            }
        }
        self.italic.push((row, 0, cells.len() as i32 - 1));
    }
}

fn check_alpha(alpha: f64) -> Result<()> {
    if alpha > 0.0 && alpha < 1.0 {
        Ok(())
    } else {
        fail("유의 수준은 0보다 크고 1보다 작아야 합니다")
    }
}

/// Room for a table of `rows` rows below its top.
fn check_rows(rows: usize) -> Result<()> {
    if rows <= LAST_ROW as usize {
        Ok(())
    } else {
        fail("결과가 시트를 벗어납니다. 입력 범위를 줄이세요.")
    }
}

pub(super) fn descriptive(
    variables: &[Variable],
    summary: bool,
    confidence: Option<f64>,
    largest: Option<u32>,
    smallest: Option<u32>,
) -> Result<Table> {
    if !summary && confidence.is_none() && largest.is_none() && smallest.is_none() {
        return fail("출력할 통계량을 하나 이상 선택하세요");
    }
    if confidence.is_some_and(|c| !(c > 0.0 && c < 100.0)) {
        return fail("신뢰 수준은 0%보다 크고 100%보다 작아야 합니다");
    }
    let mut t = Table::default();
    for (k, v) in variables.iter().enumerate() {
        let values = v.numbers()?;
        let n = values.len();
        let nf = n as f64;
        let c = Centered::new(&values);
        let sd = c.variance().sqrt();
        let mut sorted = values.clone();
        sorted.sort_by(f64::total_cmp);
        let col = k as i32 * 2;
        t.put(0, col, text(&v.name));
        t.italic.push((0, col, col + 1));
        let mut row = 2;
        let mut line = |label: String, value: Out| {
            t.put(row, col, Out::Text(label));
            t.put(row, col + 1, value);
            row += 1;
        };
        // Deviations in units of the standard deviation.
        let moment = |p: i32| sum(c.deviations.iter().map(|d| (d / sd).powi(p)));
        let spread = n > 1 && sd > 0.0;
        if summary {
            line("평균".into(), num(c.mean));
            line("표준 오차".into(), if n > 1 { num(sd / nf.sqrt()) } else { Out::Error(DIV) });
            let median = if n % 2 == 1 { sorted[n / 2] } else { (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0 };
            line("중앙값".into(), num(median));
            line("최빈값".into(), mode(&values).map_or(Out::Error("#N/A"), num));
            line("표준 편차".into(), if n > 1 { num(sd) } else { Out::Error(DIV) });
            line("분산".into(), if n > 1 { num(c.variance()) } else { Out::Error(DIV) });
            let kurtosis = if n > 3 && spread {
                num(nf * (nf + 1.0) / ((nf - 1.0) * (nf - 2.0) * (nf - 3.0)) * moment(4)
                    - 3.0 * (nf - 1.0) * (nf - 1.0) / ((nf - 2.0) * (nf - 3.0)))
            } else {
                Out::Error(DIV)
            };
            line("첨도".into(), kurtosis);
            let skewness = if n > 2 && spread { num(nf / ((nf - 1.0) * (nf - 2.0)) * moment(3)) } else { Out::Error(DIV) };
            line("왜도".into(), skewness);
            line("범위".into(), num(sorted[n - 1] - sorted[0]));
            line("최소값".into(), num(sorted[0]));
            line("최대값".into(), num(sorted[n - 1]));
            line("합".into(), num(sum(values.iter().copied())));
            line("관측수".into(), num(nf));
        }
        let kth = |k: u32| (1..=n).contains(&(k as usize)).then_some(k as usize);
        if let Some(k) = largest {
            line(format!("가장 큰 값({k})"), kth(k).map_or(Out::Error("#NUM!"), |k| num(sorted[n - k])));
        }
        if let Some(k) = smallest {
            line(format!("가장 작은 값({k})"), kth(k).map_or(Out::Error("#NUM!"), |k| num(sorted[k - 1])));
        }
        if let Some(level) = confidence {
            let half = if n > 1 {
                num(dist::t_critical_two_tailed(1.0 - level / 100.0, nf - 1.0) * sd / nf.sqrt())
            } else {
                Out::Error(DIV)
            };
            line(format!("신뢰 수준({level:.1}%)"), half);
        }
    }
    Ok(t)
}

/// The most frequent value, the first one in data order among equals, as MODE.
fn mode(values: &[f64]) -> Option<f64> {
    let mut counts = std::collections::HashMap::<u64, usize>::new();
    for v in values {
        *counts.entry((v + 0.0).to_bits()).or_default() += 1;
    }
    let most = counts.values().copied().max().filter(|&m| m > 1)?;
    values.iter().copied().find(|v| counts[&(v + 0.0).to_bits()] == most)
}

pub(super) fn regression(
    y: &Variable,
    x: &[Variable],
    constant_zero: bool,
    confidence: f64,
    residuals: bool,
    standardized: bool,
) -> Result<Table> {
    if !(confidence > 0.0 && confidence < 100.0) {
        return fail("신뢰 수준은 0%보다 크고 100%보다 작아야 합니다");
    }
    let ys = y.all_numbers()?;
    let xs = x.iter().map(Variable::all_numbers).collect::<Result<Vec<_>>>()?;
    let (n, k) = (ys.len(), xs.len());
    if xs.iter().any(|c| c.len() != n) {
        return fail("Y축과 X축 입력 범위의 행 수가 같아야 합니다");
    }
    let parameters = k + usize::from(!constant_zero);
    if n <= parameters {
        return fail(format!("관측수({n})가 추정할 계수의 수({parameters})보다 많아야 합니다"));
    }
    let fit = least_squares(&ys, &xs, !constant_zero).map_err(|e| {
        let name = |i: usize| format!("'{}'", x[i].name);
        crate::error::CellxError::Calc(match e {
            Singular::Constant { column } if constant_zero => format!("X 변수 {}의 값이 모두 0이라 계수를 정할 수 없습니다", name(column)),
            Singular::Constant { column } => format!("X 변수 {}의 값이 모두 같아 상수항과 겹칩니다. 입력에서 빼세요", name(column)),
            Singular::Dependent { column, of } => {
                let of: Vec<String> = of.into_iter().map(name).collect();
                format!("X 변수 {}은(는) {}의 선형 결합입니다(다중 공선성). 하나를 입력에서 빼세요", name(column), of.join(", "))
            }
        })
    })?;
    check_rows(if residuals || standardized { n + k + 24 } else { k + 20 })?;

    // Without a constant the sums of squares are about zero, not the mean.
    let (df_reg, df_res) = (k as f64, (n - parameters) as f64);
    let df_total = df_reg + df_res;
    let (ssr, sse) = (fit.ss_regression, fit.ss_residual);
    let sst = ssr + sse;
    let mse = sse / df_res;
    let se = mse.sqrt();
    let r2 = if sst == 0.0 { f64::NAN } else { ssr / sst };
    let f = (ssr / df_reg) / mse;

    let mut t = Table::default();
    t.put(0, 0, text("요약 출력"));
    t.header(2, &["회귀분석 통계량", ""]);
    t.row(3, [text("다중 상관계수"), num(r2.sqrt())]);
    t.row(4, [text("결정계수"), num(r2)]);
    t.row(5, [text("조정된 결정계수"), num(1.0 - (1.0 - r2) * df_total / df_res)]);
    t.row(6, [text("표준 오차"), num(se)]);
    t.row(7, [text("관측수"), num(n as f64)]);

    t.put(9, 0, text("분산 분석"));
    t.header(10, &["", "자유도", "제곱합", "제곱 평균", "F 비", "유의한 F"]);
    t.row(11, [text("회귀"), num(df_reg), num(ssr), num(ssr / df_reg), divided(ssr / df_reg, mse)]);
    t.put(11, 5, if mse == 0.0 { Out::Error(DIV) } else { num(dist::f_right_tail(f, df_reg, df_res)) });
    t.row(12, [text("잔차"), num(df_res), num(sse), num(mse)]);
    t.row(13, [text("계"), num(df_total), num(sst)]);

    let lower = format!("하위 {confidence:.1}%");
    let upper = format!("상위 {confidence:.1}%");
    t.header(15, &["", "계수", "표준 오차", "t 통계량", "P-값", "하위 95%", "상위 95%", &lower, &upper]);
    let t95 = dist::t_critical_two_tailed(0.05, df_res);
    let t_chosen = dist::t_critical_two_tailed(1.0 - confidence / 100.0, df_res);
    let coefficient = |name: &str, b: f64, error: f64| {
        [
            text(name),
            num(b),
            num(error),
            divided(b, error),
            if error == 0.0 { Out::Error(DIV) } else { num(dist::t_two_tailed(b / error, df_res)) },
            num(b - t95 * error),
            num(b + t95 * error),
            num(b - t_chosen * error),
            num(b + t_chosen * error),
        ]
    };
    match fit.intercept {
        Some((a, factor)) => t.row(16, coefficient("Y 절편", a, factor * se)),
        None => {
            t.row(16, [text("Y 절편"), num(0.0)]);
            for c in 2..9 {
                t.put(16, c, Out::Error("#N/A"));
            }
        }
    }
    for (i, v) in x.iter().enumerate() {
        t.row(17 + i as i32, coefficient(&v.name, fit.coefficients[i], fit.error_factors[i] * se));
    }

    if residuals || standardized {
        let top = 20 + k as i32;
        t.put(top, 0, text("잔차 출력"));
        let mut head = vec!["관측수", "예측치 Y", "잔차"];
        if standardized {
            head.push("표준 잔차");
        }
        t.header(top + 2, &head);
        let spread = Centered::new(&fit.residuals).variance().sqrt();
        for (i, (&e, &actual)) in fit.residuals.iter().zip(&ys).enumerate() {
            let row = top + 3 + i as i32;
            t.row(row, [num((i + 1) as f64), num(actual - e), num(e)]);
            if standardized {
                t.put(row, 3, divided(e, spread));
            }
        }
    }
    Ok(t)
}

/// 요약표 rows: name, count, sum, mean and variance of each group.
fn group_summary(t: &mut Table, top: i32, groups: &[(String, Vec<f64>)]) -> i32 {
    for (i, (name, values)) in groups.iter().enumerate() {
        let c = Centered::new(values);
        let n = values.len();
        t.row(top + i as i32, [
            text(name),
            num(n as f64),
            num(sum(values.iter().copied())),
            num(c.mean),
            if n > 1 { num(c.variance()) } else { Out::Error(DIV) },
        ]);
    }
    top + groups.len() as i32
}

/// An ANOVA table from (name, sum of squares, df) sources and the residual,
/// whose mean square divides every F.
fn anova_rows(t: &mut Table, top: i32, sources: &[(&str, f64, f64)], residual: (f64, f64), total: (f64, f64), alpha: f64) {
    t.put(top, 0, text("분산 분석"));
    t.header(top + 1, &["변동의 요인", "제곱합", "자유도", "제곱 평균", "F 비", "P-값", "F 기각치"]);
    let mse = residual.0 / residual.1;
    let mut row = top + 2;
    for &(name, ss, df) in sources {
        let ms = ss / df;
        let f = ms / mse;
        t.row(row, [
            text(name),
            num(ss),
            num(df),
            num(ms),
            divided(ms, mse),
            if mse == 0.0 { Out::Error(DIV) } else { num(dist::f_right_tail(f, df, residual.1)) },
            num(dist::f_inverse_right(alpha, df, residual.1)),
        ]);
        row += 1;
    }
    t.row(row, [text("잔차"), num(residual.0), num(residual.1), num(mse)]);
    t.row(row + 2, [text("계"), num(total.0), num(total.1)]);
}

/// All values shifted by one of them: the sums of squares do not change, and
/// a large common offset no longer eats their digits.
fn shifted(groups: &[Vec<f64>]) -> Vec<Vec<f64>> {
    let shift = groups.first().and_then(|g| g.first()).copied().unwrap_or(0.0);
    groups.iter().map(|g| g.iter().map(|v| v - shift).collect()).collect()
}

fn mean(v: &[f64]) -> f64 {
    sum(v.iter().copied()) / v.len() as f64
}

fn square(v: f64) -> f64 {
    v * v
}

pub(super) fn anova_single(variables: &[Variable], alpha: f64) -> Result<Table> {
    check_alpha(alpha)?;
    let groups = variables.iter().map(|v| Ok((v.name.clone(), v.numbers()?))).collect::<Result<Vec<_>>>()?;
    let count: usize = groups.iter().map(|g| g.1.len()).sum();
    if groups.len() < 2 || count <= groups.len() {
        return fail("분산 분석에는 2개 이상의 그룹과, 그룹 수보다 많은 관측값이 필요합니다");
    }
    let values = shifted(&groups.iter().map(|g| g.1.clone()).collect::<Vec<_>>());
    let grand = sum(values.iter().flatten().copied()) / count as f64;
    let between = sum(values.iter().map(|g| g.len() as f64 * square(mean(g) - grand)));
    let within = sum(values.iter().map(|g| Centered::new(g).ss()));
    let k = groups.len() as f64;
    let mut t = Table::default();
    t.put(0, 0, text("분산 분석: 일원 배치법"));
    t.put(2, 0, text("요약표"));
    t.header(3, &["인자의 수준", "관측수", "합", "평균", "분산"]);
    let end = group_summary(&mut t, 4, &groups);
    anova_rows(&mut t, end + 2, &[("처리", between, k - 1.0)], (within, count as f64 - k), (between + within, count as f64 - 1.0), alpha);
    Ok(t)
}

pub(super) fn anova_two(rows: &[String], columns: &[String], values: &[Vec<f64>], alpha: f64) -> Result<Table> {
    check_alpha(alpha)?;
    let (a, b) = (rows.len(), columns.len());
    if a < 2 || b < 2 {
        return fail("이원 배치법에는 2행 2열 이상의 데이터가 필요합니다");
    }
    check_rows(a + b + 20)?;
    let column = |v: &[Vec<f64>], j: usize| v.iter().map(|r| r[j]).collect::<Vec<f64>>();
    let v = shifted(values);
    let grand = sum(v.iter().flatten().copied()) / (a * b) as f64;
    let row_means: Vec<f64> = v.iter().map(|r| mean(r)).collect();
    let column_means: Vec<f64> = (0..b).map(|j| mean(&column(&v, j))).collect();
    let ss_rows = b as f64 * sum(row_means.iter().map(|m| square(m - grand)));
    let ss_columns = a as f64 * sum(column_means.iter().map(|m| square(m - grand)));
    let residual = sum(v.iter().zip(&row_means).flat_map(|(r, rm)| r.iter().zip(&column_means).map(move |(y, cm)| square(y - rm - cm + grand))));
    let total = sum(v.iter().flatten().map(|y| square(y - grand)));

    let mut t = Table::default();
    t.put(0, 0, text("분산 분석: 반복 없는 이원 배치법"));
    t.header(2, &["요약표", "관측수", "합", "평균", "분산"]);
    let row_groups: Vec<_> = rows.iter().cloned().zip(values.iter().cloned()).collect();
    let end = group_summary(&mut t, 3, &row_groups);
    let column_groups: Vec<_> = columns.iter().enumerate().map(|(j, n)| (n.clone(), column(values, j))).collect();
    let end = group_summary(&mut t, end + 1, &column_groups);
    let (dfa, dfb) = (a as f64 - 1.0, b as f64 - 1.0);
    anova_rows(&mut t, end + 2, &[("인자 A(행)", ss_rows, dfa), ("인자 B(열)", ss_columns, dfb)], (residual, dfa * dfb), (total, (a * b) as f64 - 1.0), alpha);
    Ok(t)
}

/// `values` are the data rows; every `per` of them belong to one sample.
pub(super) fn anova_replicated(samples: &[String], columns: &[String], values: &[Vec<f64>], per: usize, alpha: f64) -> Result<Table> {
    check_alpha(alpha)?;
    let (a, b) = (samples.len(), columns.len());
    check_rows(a * 7 + 30)?;
    let v = shifted(values);
    // The values of one cell (sample i, column j).
    let cell = |v: &[Vec<f64>], i: usize, j: usize| v[i * per..(i + 1) * per].iter().map(|r| r[j]).collect::<Vec<f64>>();
    let grand = sum(v.iter().flatten().copied()) / (a * b * per) as f64;
    let means: Vec<Vec<f64>> = (0..a).map(|i| (0..b).map(|j| mean(&cell(&v, i, j))).collect()).collect();
    let a_means: Vec<f64> = means.iter().map(|r| mean(r)).collect();
    let b_means: Vec<f64> = (0..b).map(|j| mean(&means.iter().map(|r| r[j]).collect::<Vec<_>>())).collect();
    let ss_a = (b * per) as f64 * sum(a_means.iter().map(|m| square(m - grand)));
    let ss_b = (a * per) as f64 * sum(b_means.iter().map(|m| square(m - grand)));
    let ss_ab = per as f64 * sum((0..a).flat_map(|i| (0..b).map(move |j| (i, j))).map(|(i, j)| square(means[i][j] - a_means[i] - b_means[j] + grand)));
    let residual = sum((0..a).flat_map(|i| (0..b).map(move |j| (i, j))).map(|(i, j)| Centered::new(&cell(&v, i, j)).ss()));
    let total = sum(v.iter().flatten().map(|y| square(y - grand)));

    let mut t = Table::default();
    t.put(0, 0, text("분산 분석: 반복 있는 이원 배치법"));
    let mut head: Vec<&str> = vec!["요약표"];
    head.extend(columns.iter().map(String::as_str));
    head.push("계");
    t.header(2, &head);
    let mut top = 3;
    for i in 0..=a {
        let name = if i < a { samples[i].as_str() } else { "계" };
        t.put(top, 0, text(name));
        t.italic.push((top, 0, 0));
        for (r, label) in ["관측수", "합", "평균", "분산"].iter().enumerate() {
            t.put(top + 1 + r as i32, 0, text(*label));
        }
        // Per column, then (for a sample) all of its values together.
        let mut blocks: Vec<Vec<f64>> = (0..b)
            .map(|j| if i < a { cell(values, i, j) } else { values.iter().map(|r| r[j]).collect() })
            .collect();
        if i < a {
            blocks.push(blocks.concat());
        }
        for (j, block) in blocks.iter().enumerate() {
            let c = Centered::new(block);
            let col = j as i32 + 1;
            t.put(top + 1, col, num(block.len() as f64));
            t.put(top + 2, col, num(sum(block.iter().copied())));
            t.put(top + 3, col, num(c.mean));
            t.put(top + 4, col, num(c.variance()));
        }
        top += 6;
    }
    let (dfa, dfb) = (a as f64 - 1.0, b as f64 - 1.0);
    let n = (a * b * per) as f64;
    anova_rows(
        &mut t,
        top + 1,
        &[("인자 A(행)", ss_a, dfa), ("인자 B(열)", ss_b, dfb), ("교호작용", ss_ab, dfa * dfb)],
        (residual, n - (a * b) as f64),
        (total, n - 1.0),
        alpha,
    );
    Ok(t)
}

struct Sample {
    n: f64,
    mean: f64,
    variance: f64,
}

fn sample(name: &str, values: &[f64]) -> Result<Sample> {
    if values.len() < 2 {
        return fail(format!("'{name}'에는 숫자가 2개 이상 필요합니다"));
    }
    let c = Centered::new(values);
    Ok(Sample { n: values.len() as f64, mean: c.mean, variance: c.variance() })
}

/// The title, the two variable names and the rows of a two-column table.
fn two_columns(title: &str, names: (&str, &str), rows: Vec<(&str, Out, Option<Out>)>) -> Table {
    let mut t = Table::default();
    t.put(0, 0, text(title));
    t.header(2, &["", names.0, names.1]);
    for (i, (label, a, b)) in rows.into_iter().enumerate() {
        let row = 3 + i as i32;
        t.put(row, 0, text(label));
        t.put(row, 1, a);
        if let Some(b) = b {
            t.put(row, 2, b);
        }
    }
    t
}

/// The statistic and its p-values and critical values.
fn t_rows(stat: f64, df: f64, alpha: f64) -> Vec<(&'static str, Out, Option<Out>)> {
    let p = if stat.is_finite() { dist::t_two_tailed(stat, df) } else { f64::NAN };
    let value = |v: f64| if stat.is_finite() { num(v) } else { Out::Error(DIV) };
    vec![
        ("자유도", num(df), None),
        ("t 통계량", value(stat), None),
        ("P(T<=t) 단측 검정", value(p / 2.0), None),
        ("t 기각치 단측 검정", num(dist::t_critical_two_tailed(2.0 * alpha.min(0.5), df)), None),
        ("P(T<=t) 양측 검정", value(p), None),
        ("t 기각치 양측 검정", num(dist::t_critical_two_tailed(alpha, df)), None),
    ]
}

pub(super) fn t_paired(na: &str, nb: &str, a: &[f64], b: &[f64], alpha: f64, difference: f64) -> Result<Table> {
    check_alpha(alpha)?;
    if a.len() != b.len() {
        return fail("쌍체 비교의 두 범위는 크기가 같아야 합니다");
    }
    let (x, y) = (sample(na, a)?, sample(nb, b)?);
    let d = Centered::new(&a.iter().zip(b).map(|(a, b)| a - b).collect::<Vec<_>>());
    let stat = (d.mean - difference) / (d.variance() / x.n).sqrt();
    let (ca, cb) = (Centered::new(a), Centered::new(b));
    let cross = sum(ca.deviations.iter().zip(&cb.deviations).map(|(a, b)| a * b));
    let pearson = divided(cross, (ca.ss() * cb.ss()).sqrt());
    let mut rows = vec![
        ("평균", num(x.mean), Some(num(y.mean))),
        ("분산", num(x.variance), Some(num(y.variance))),
        ("관측수", num(x.n), Some(num(y.n))),
        ("피어슨 상관 계수", pearson, None),
        ("가설 평균차", num(difference), None),
    ];
    rows.extend(t_rows(stat, x.n - 1.0, alpha));
    Ok(two_columns("t-검정: 쌍체 비교", (na, nb), rows))
}

pub(super) fn t_two(na: &str, nb: &str, a: &[f64], b: &[f64], equal: bool, alpha: f64, difference: f64) -> Result<Table> {
    check_alpha(alpha)?;
    let (x, y) = (sample(na, a)?, sample(nb, b)?);
    let mut rows = vec![
        ("평균", num(x.mean), Some(num(y.mean))),
        ("분산", num(x.variance), Some(num(y.variance))),
        ("관측수", num(x.n), Some(num(y.n))),
    ];
    let (standard_error, df) = if equal {
        let df = x.n + y.n - 2.0;
        let pooled = ((x.n - 1.0) * x.variance + (y.n - 1.0) * y.variance) / df;
        rows.push(("공동(Pooled) 분산", num(pooled), None));
        ((pooled * (1.0 / x.n + 1.0 / y.n)).sqrt(), df)
    } else {
        let (u, v) = (x.variance / x.n, y.variance / y.n);
        // Welch–Satterthwaite, rounded to a whole number as the ToolPak does.
        let df = (square(u + v) / (square(u) / (x.n - 1.0) + square(v) / (y.n - 1.0))).round();
        if !df.is_finite() {
            return fail("두 변수의 분산이 모두 0이라 검정할 수 없습니다");
        }
        ((u + v).sqrt(), df)
    };
    rows.push(("가설 평균차", num(difference), None));
    rows.extend(t_rows((x.mean - y.mean - difference) / standard_error, df, alpha));
    let title = if equal { "t-검정: 등분산 가정 두 집단" } else { "t-검정: 이분산 가정 두 집단" };
    Ok(two_columns(title, (na, nb), rows))
}

pub(super) fn f_test(na: &str, nb: &str, a: &[f64], b: &[f64], alpha: f64) -> Result<Table> {
    check_alpha(alpha)?;
    let (x, y) = (sample(na, a)?, sample(nb, b)?);
    if y.variance == 0.0 {
        return fail(format!("'{nb}'의 분산이 0이라 F 비를 계산할 수 없습니다"));
    }
    let f = x.variance / y.variance;
    let (d1, d2) = (x.n - 1.0, y.n - 1.0);
    // The tail on the side of the observed ratio, as the ToolPak reports it.
    let upper = f > 1.0;
    // The lower tail of F(d1, d2) is the upper tail of 1/F with the degrees swapped.
    let (p, critical) = if upper {
        (dist::f_right_tail(f, d1, d2), dist::f_inverse_right(alpha, d1, d2))
    } else {
        (dist::f_right_tail(1.0 / f, d2, d1), 1.0 / dist::f_inverse_right(alpha, d2, d1))
    };
    let rows = vec![
        ("평균", num(x.mean), Some(num(y.mean))),
        ("분산", num(x.variance), Some(num(y.variance))),
        ("관측수", num(x.n), Some(num(y.n))),
        ("자유도", num(d1), Some(num(d2))),
        ("F 비", num(f), None),
        ("P(F<=f) 단측 검정", num(p), None),
        ("F 기각치: 단측 검정", num(critical), None),
    ];
    Ok(two_columns("F-검정: 분산에 대한 두 집단", (na, nb), rows))
}

pub(super) fn z_test(na: &str, nb: &str, a: &[f64], b: &[f64], known: (f64, f64), alpha: f64, difference: f64) -> Result<Table> {
    check_alpha(alpha)?;
    if !(known.0 > 0.0 && known.1 > 0.0) {
        return fail("알려진 분산은 0보다 커야 합니다");
    }
    let (x, y) = (Centered::new(a), Centered::new(b));
    let (n, m) = (a.len() as f64, b.len() as f64);
    let z = (x.mean - y.mean - difference) / (known.0 / n + known.1 / m).sqrt();
    let p = dist::normal_right_tail(z.abs());
    let rows = vec![
        ("평균", num(x.mean), Some(num(y.mean))),
        ("기지의 분산", num(known.0), Some(num(known.1))),
        ("관측수", num(n), Some(num(m))),
        ("가설 평균차", num(difference), None),
        ("z 통계량", num(z), None),
        ("P(Z<=z) 단측 검정", num(p), None),
        ("z 기각치 단측 검정", num(dist::normal_inverse_right(alpha)), None),
        ("P(Z<=z) 양측 검정", num(2.0 * p), None),
        ("z 기각치 양측 검정", num(dist::normal_inverse_right(alpha / 2.0)), None),
    ];
    Ok(two_columns("z-검정: 평균에 대한 두 집단", (na, nb), rows))
}

/// 상관 분석 (`correlation`) or 공분산 분석: the lower triangle of the matrix.
pub(super) fn matrix(variables: &[Variable], correlation: bool) -> Result<Table> {
    let columns = variables.iter().map(Variable::all_numbers).collect::<Result<Vec<_>>>()?;
    let n = columns[0].len();
    if n.saturating_mul(columns.len() * columns.len()) > 2_000_000_000 {
        return fail("변수와 관측값이 너무 많습니다. 입력 범위를 줄이세요.");
    }
    let centered: Vec<Centered> = columns.iter().map(|c| Centered::new(c)).collect();
    let squares: Vec<f64> = centered.iter().map(Centered::ss).collect();
    let mut t = Table::default();
    t.italic.push((0, 0, variables.len() as i32));
    for (i, v) in variables.iter().enumerate() {
        let at = i as i32 + 1;
        t.put(0, at, text(&v.name));
        t.put(at, 0, text(&v.name));
        t.italic.push((at, 0, 0));
        for j in 0..=i {
            let cross = sum(centered[i].deviations.iter().zip(&centered[j].deviations).map(|(a, b)| a * b));
            let value = if !correlation {
                num(cross / n as f64)
            } else if squares[i] == 0.0 || squares[j] == 0.0 {
                Out::Error(DIV)
            } else if i == j {
                num(1.0)
            } else {
                num((cross / (squares[i].sqrt() * squares[j].sqrt())).clamp(-1.0, 1.0))
            };
            t.put(at, j as i32 + 1, value);
        }
    }
    Ok(t)
}

/// A column (or, for row input, a row) of results beside the input.
fn series_table(columns: Vec<Vec<Option<f64>>>, across: bool) -> Table {
    let mut t = Table::default();
    for (k, column) in columns.into_iter().enumerate() {
        for (i, v) in column.into_iter().enumerate() {
            let (row, col) = if across { (k, i) } else { (i, k) };
            t.put(row as i32, col as i32, v.map_or(Out::Error("#N/A"), num));
        }
    }
    t
}

/// sqrt(Σ (actual − forecast)² / count) over `count` pairs ending at `end`.
fn standard_error(actual: &[f64], forecast: &[Option<f64>], end: usize, count: usize) -> Option<f64> {
    let mut squares = 0.0;
    for i in (end + 1).checked_sub(count)?..=end {
        squares += square(actual[i] - forecast[i]?);
    }
    Some((squares / count as f64).sqrt())
}

pub(super) fn moving_average(values: &[f64], interval: usize, errors: bool, across: bool) -> Result<Table> {
    let n = values.len();
    if interval < 2 || interval > n {
        return fail(format!("구간은 2 이상, 데이터 수({n}) 이하여야 합니다"));
    }
    if n.saturating_mul(interval) > 100_000_000 {
        return fail("구간과 데이터가 너무 큽니다. 구간이나 입력 범위를 줄이세요.");
    }
    let average: Vec<Option<f64>> = (0..n).map(|i| (i + 1 >= interval).then(|| mean(&values[i + 1 - interval..=i]))).collect();
    let mut columns = vec![average];
    if errors {
        let e = (0..n).map(|i| standard_error(values, &columns[0], i, interval)).collect();
        columns.push(e);
    }
    Ok(series_table(columns, across))
}

pub(super) fn exp_smoothing(values: &[f64], damping: f64, errors: bool, across: bool) -> Result<Table> {
    if !(0.0..1.0).contains(&damping) {
        return fail("감쇠 인수는 0 이상 1 미만이어야 합니다");
    }
    let mut smooth: Vec<Option<f64>> = vec![None];
    for i in 1..values.len() {
        let before = smooth[i - 1].unwrap_or(values[0]);
        smooth.push(Some((1.0 - damping) * values[i - 1] + damping * before));
    }
    let mut columns = vec![smooth];
    if errors {
        // The three forecasts before and including this one.
        let e = (0..values.len()).map(|i| i.checked_sub(1).filter(|_| i >= 4).and_then(|end| standard_error(values, &columns[0], end, 3))).collect();
        columns.push(e);
    }
    Ok(series_table(columns, across))
}

pub(super) fn rank_percentile(variables: &[Variable]) -> Result<Table> {
    let mut t = Table::default();
    for (k, v) in variables.iter().enumerate() {
        // Points keep their position in the range; empty cells are left out.
        let points: Vec<(usize, f64)> = v.values.iter().enumerate().filter_map(|(i, v)| v.map(|v| (i + 1, v))).collect();
        let n = points.len();
        if n == 0 {
            return fail(format!("'{}'에 숫자가 없습니다", v.name));
        }
        check_rows(n + 1)?;
        let mut order = points;
        order.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        let col = k as i32 * 4;
        t.italic.push((0, col, col + 3));
        for (i, h) in ["포인트", v.name.as_str(), "순위", "백분율"].iter().enumerate() {
            t.put(0, col + i as i32, text(*h));
        }
        let mut start = 0;
        while start < n {
            let value = order[start].1;
            let end = start + order[start..].iter().take_while(|p| p.1 == value).count();
            // PERCENTRANK: the share of the other values that are smaller.
            let percent = if n == 1 { 1.0 } else { (n - end) as f64 / (n - 1) as f64 };
            for (i, p) in order[start..end].iter().enumerate() {
                let row = (start + i) as i32 + 1;
                t.put(row, col, num(p.0 as f64));
                t.put(row, col + 1, num(p.1));
                t.put(row, col + 2, num((start + 1) as f64));
                t.put(row, col + 3, num(percent));
            }
            start = end;
        }
        t.formats.push((1, n as i32, col + 3, "0.00%"));
    }
    Ok(t)
}
