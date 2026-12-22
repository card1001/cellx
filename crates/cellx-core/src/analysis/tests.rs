//! Reference values: NIST StRD certified values (Longley, NumAcc4, SmLs),
//! R's `sleep` data, and scipy 1.18.1 / statsmodels for the rest.

use super::math::{least_squares, Singular};
use super::*;
use AnalysisTool as T;

fn put_columns(wb: &mut Workbook, sheet: u32, first_col: i32, columns: &[&[f64]]) {
    let mut cells = Vec::new();
    for (c, values) in columns.iter().enumerate() {
        for (r, v) in values.iter().enumerate() {
            cells.push((r as i32 + 1, first_col + c as i32, v.to_string()));
        }
    }
    wb.set_inputs(sheet, &cells).unwrap();
}

fn book(columns: &[&[f64]]) -> Workbook {
    let mut wb = Workbook::new().unwrap();
    put_columns(&mut wb, 0, 1, columns);
    wb
}

fn options(tool: AnalysisTool, input: &str, input2: &str) -> AnalysisOptions {
    AnalysisOptions { tool, input: input.into(), input2: input2.into(), by_rows: false, labels: false, output: Some("M1".into()), overwrite: false }
}

fn run(wb: &mut Workbook, o: &AnalysisOptions) -> AnalysisResult {
    let r = wb.analyze(0, o).unwrap();
    assert!(r.written);
    r
}

/// The cell at (row, column) of the result table, 0-based.
fn at(wb: &Workbook, r: &AnalysisResult, row: i32, col: i32) -> Scalar {
    wb.value(r.sheet, r.range.r0 + row, r.range.c0 + col).unwrap()
}

fn n(wb: &Workbook, r: &AnalysisResult, row: i32, col: i32) -> f64 {
    match at(wb, r, row, col) {
        Scalar::Number(v) => v,
        other => panic!("({row}, {col}) is {other:?}"),
    }
}

fn s(wb: &Workbook, r: &AnalysisResult, row: i32, col: i32) -> String {
    match at(wb, r, row, col) {
        Scalar::Text(t) | Scalar::Error(t) => t,
        other => panic!("({row}, {col}) is {other:?}"),
    }
}

#[track_caller]
fn close(a: f64, b: f64, relative: f64) {
    assert!((a - b).abs() <= relative * b.abs().max(1e-300), "{a} != {b}");
}

/// Column `col` of the rows starting at `row`.
#[track_caller]
fn column(wb: &Workbook, r: &AnalysisResult, row: i32, col: i32, expected: &[f64], relative: f64) {
    for (i, e) in expected.iter().enumerate() {
        close(n(wb, r, row + i as i32, col), *e, relative);
    }
}

const SLEEP1: [f64; 10] = [0.7, -1.6, -0.2, -1.2, -0.1, 3.4, 3.7, 0.8, 0.0, 2.0];
const SLEEP2: [f64; 10] = [1.9, 0.8, 1.1, 0.1, -0.1, 4.4, 5.5, 1.6, 4.6, 3.4];

#[test]
fn descriptive_statistics() {
    let mut wb = book(&[&[3.0, 4.0, 5.0, 2.0, 3.0, 4.0, 5.0, 6.0, 4.0, 7.0]]);
    let tool = T::Descriptive { summary: true, confidence: Some(95.0), largest: Some(2), smallest: Some(2) };
    let r = run(&mut wb, &options(tool, "A1:A10", ""));
    assert_eq!((s(&wb, &r, 0, 0), s(&wb, &r, 2, 0)), ("열 1".into(), "평균".into()));
    column(
        &wb,
        &r,
        2,
        1,
        &[4.3, 0.47258156262526085, 4.0, 4.0, 1.4944341180973264, 2.2333333333333334, -0.15179963720841405, 0.3595430714067974, 5.0, 2.0, 7.0, 43.0, 10.0, 6.0, 3.0],
        1e-13,
    );
    assert_eq!(s(&wb, &r, 17, 0), "신뢰 수준(95.0%)");
    close(n(&wb, &r, 17, 1), 1.0690537668991023, 1e-12);
}

#[test]
fn numacc4_keeps_its_digits() {
    let mut values = vec![10000000.2];
    for _ in 0..500 {
        values.extend([10000000.1, 10000000.3]);
    }
    let mut wb = book(&[&values]);
    let tool = T::Descriptive { summary: true, confidence: None, largest: None, smallest: None };
    let r = run(&mut wb, &options(tool, "A:A", ""));
    close(n(&wb, &r, 2, 1), 10000000.2, 1e-15);
    // NIST certifies 0.1; the doubles themselves limit the digits to about 8.
    close(n(&wb, &r, 6, 1), 0.1, 1e-8);
}

#[test]
fn t_tests_on_the_sleep_data() {
    let mut wb = book(&[&SLEEP1, &SLEEP2]);
    let r = run(&mut wb, &options(T::TPaired { alpha: 0.05, difference: 0.0 }, "A1:A10", "B1:B10"));
    assert_eq!(s(&wb, &r, 0, 0), "t-검정: 쌍체 비교");
    close(n(&wb, &r, 6, 1), 0.7951702058335779, 1e-12);
    column(&wb, &r, 8, 1, &[9.0, -4.062127683382037, 0.002832890197384273 / 2.0, 1.833112932656237, 0.002832890197384273, 2.262157162798205], 1e-10);

    let mut o = options(T::TEqual { alpha: 0.05, difference: 0.0 }, "A1:A10", "B1:B10");
    o.output = Some("R1".into());
    let r = run(&mut wb, &o);
    column(&wb, &r, 8, 1, &[18.0, -1.8608134674868524, 0.07918671421593822 / 2.0], 1e-10);

    o.tool = T::TUnequal { alpha: 0.05, difference: 0.0 };
    o.output = Some("W1".into());
    let r = run(&mut wb, &o);
    // df 17.776 is rounded to 18.
    column(&wb, &r, 7, 1, &[18.0, -1.8608134674868526, 0.07918671421593813 / 2.0], 1e-10);
    close(n(&wb, &r, 12, 1), 2.1009220402410382, 1e-10);
}

#[test]
fn f_and_z_tests() {
    let mut wb = book(&[&SLEEP1, &SLEEP2]);
    let r = run(&mut wb, &options(T::FTest { alpha: 0.05 }, "A1:A10", "B1:B10"));
    column(&wb, &r, 7, 1, &[0.7983426179983923, 0.37135996586302267, 0.3145749061513078], 1e-10);
    let mut o = options(T::FTest { alpha: 0.05 }, "B1:B10", "A1:A10");
    o.output = Some("R1".into());
    let r = run(&mut wb, &o);
    column(&wb, &r, 7, 1, &[1.2525950355841002, 0.3713599658630222, 3.178893104458269], 1e-10);

    let tool = T::ZTest { alpha: 0.05, difference: 0.0, variance1: 3.0, variance2: 4.0 };
    let mut o = options(tool, "A1:A10", "B1:B10");
    o.output = Some("W1".into());
    let r = run(&mut wb, &o);
    column(&wb, &r, 7, 1, &[-1.8884612027483414, 0.029482030830311805, 1.6448536269514729, 0.05896406166062361, 1.9599639845400545], 1e-10);
}

#[test]
fn one_way_anova_with_labels_and_uneven_groups() {
    let mut wb = book(&[&[6.0, 8.0, 4.0, 5.0, 3.0, 4.0], &[8.0, 12.0, 9.0, 11.0, 6.0, 8.0], &[13.0, 9.0, 11.0, 8.0, 7.0, 12.0]]);
    let r = run(&mut wb, &options(T::AnovaSingle { alpha: 0.05 }, "A1:C6", ""));
    column(&wb, &r, 4, 1, &[6.0, 6.0, 6.0], 1e-15);
    // Title, summary of 3 groups, blank rows, then 처리 at row 11.
    assert_eq!(s(&wb, &r, 11, 0), "처리");
    close(n(&wb, &r, 11, 4), 9.264705882352942, 1e-12);
    close(n(&wb, &r, 11, 5), 0.0023987773293929083, 1e-10);
    close(n(&wb, &r, 11, 6), 3.682320343673241, 1e-10);
}

/// NIST SmLs01/04: nine groups of 21 values around `base`.
fn smls(base: f64) -> (Workbook, AnalysisResult) {
    let groups: Vec<Vec<f64>> = [0.4, 0.3, 0.5, 0.3, 0.5, 0.3, 0.5, 0.3, 0.5]
        .iter()
        .map(|d| {
            let mut v = vec![base + d];
            for _ in 0..10 {
                v.extend([base + d - 0.1, base + d + 0.1]);
            }
            v
        })
        .collect();
    let columns: Vec<&[f64]> = groups.iter().map(Vec::as_slice).collect();
    let mut wb = book(&columns);
    let r = run(&mut wb, &options(T::AnovaSingle { alpha: 0.05 }, "A1:I21", ""));
    (wb, r)
}

#[test]
fn ill_conditioned_anova() {
    // Certified: between 1.68, within 1.8, F 21.
    for (base, tolerance) in [(1.0, 1e-13), (1_000_000.0, 1e-8)] {
        let (wb, r) = smls(base);
        close(n(&wb, &r, 17, 1), 1.68, tolerance);
        close(n(&wb, &r, 18, 1), 1.8, tolerance);
        close(n(&wb, &r, 17, 4), 21.0, tolerance);
    }
}

#[test]
fn two_way_anova() {
    let mut wb = book(&[&[9.0, 5.0, 10.0], &[7.0, 4.0, 12.0], &[6.0, 7.0, 9.0], &[8.0, 3.0, 11.0]]);
    let r = run(&mut wb, &options(T::AnovaTwo { alpha: 0.05 }, "A1:D3", ""));
    // 3 row and 4 column summaries, then 인자 A.
    assert_eq!(s(&wb, &r, 15, 0), "인자 A(행)");
    close(n(&wb, &r, 15, 1), 66.1666666666667, 1e-12);
    close(n(&wb, &r, 15, 4), 11.130841121495333, 1e-12);
    close(n(&wb, &r, 15, 5), 0.009568849493795155, 1e-10);
    close(n(&wb, &r, 15, 6), 5.143252849784718, 1e-10);
    close(n(&wb, &r, 16, 4), 0.10280373831775996, 1e-10);
    close(n(&wb, &r, 16, 5), 0.9554334435468271, 1e-10);
    close(n(&wb, &r, 17, 1), 17.833333333333332, 1e-12);
}

#[test]
fn anova_with_replication() {
    let mut wb = Workbook::new().unwrap();
    let rows = [["", "x", "y", "z"], ["a", "4", "5", "6"], ["", "5", "7", "8"], ["", "6", "6", "9"], ["b", "8", "9", "12"], ["", "7", "9", "13"], ["", "9", "11", "11"]];
    for (i, row) in rows.iter().enumerate() {
        for (j, v) in row.iter().enumerate().filter(|(_, v)| !v.is_empty()) {
            wb.set_input(0, i as i32 + 1, j as i32 + 1, v).unwrap();
        }
    }
    let r = run(&mut wb, &options(T::AnovaReplicated { alpha: 0.05, rows_per_sample: 3 }, "A1:D7", ""));
    assert_eq!((s(&wb, &r, 2, 1), s(&wb, &r, 2, 4), s(&wb, &r, 3, 0), s(&wb, &r, 9, 0)), ("x".into(), "계".into(), "a".into(), "b".into()));
    // Sample a: count and sum of all its values.
    column(&wb, &r, 4, 4, &[9.0, 56.0], 1e-15);
    // Three blocks of 6 rows, a blank row, then the ANOVA table.
    assert_eq!(s(&wb, &r, 24, 0), "인자 A(행)");
    close(n(&wb, &r, 24, 4), 47.34782608695651, 1e-12);
    close(n(&wb, &r, 24, 5), 1.696073230245739e-05, 1e-10);
    close(n(&wb, &r, 25, 4), 13.21739130434787, 1e-12);
    close(n(&wb, &r, 26, 4), 0.5217391304347782, 1e-10);
    close(n(&wb, &r, 26, 5), 0.6063550013440026, 1e-10);
    close(n(&wb, &r, 27, 1), 15.333333333333336, 1e-12);
    close(n(&wb, &r, 24, 6), 4.747225346722515, 1e-10);
    assert!(wb.analyze(0, &options(T::AnovaReplicated { alpha: 0.05, rows_per_sample: 4 }, "A1:D7", "")).is_err());
}

const X1: [f64; 8] = [2.0, 3.0, 5.0, 7.0, 9.0, 11.0, 12.0, 15.0];
const X2: [f64; 8] = [1.0, 4.0, 2.0, 8.0, 5.0, 7.0, 9.0, 6.0];
const Y: [f64; 8] = [5.1, 9.8, 11.2, 22.7, 23.9, 30.2, 35.0, 36.8];

fn regression(constant_zero: bool) -> AnalysisTool {
    T::Regression { constant_zero, confidence: 99.0, residuals: true, standardized: true }
}

#[test]
fn multiple_regression() {
    let mut wb = book(&[&X1, &X2, &Y]);
    let r = run(&mut wb, &options(regression(false), "C1:C8", "A1:B8"));
    column(&wb, &r, 4, 1, &[0.998590788171857, 0.9980271034405997], 1e-12);
    column(&wb, &r, 11, 4, &[1771.5413116559535], 1e-10);
    close(n(&wb, &r, 11, 5), 7.454880726136704e-08, 1e-9);
    column(&wb, &r, 16, 1, &[-0.8667831295233408, 2.0509857748939355, 1.1993137010232109], 1e-12);
    column(&wb, &r, 16, 2, &[0.43809880534110685, 0.06279951191481624, 0.1018559033147836], 1e-12);
    column(&wb, &r, 16, 4, &[0.10477742905869804, 5.057307245780096e-07, 7.77286019097617e-05], 1e-9);
    assert_eq!(s(&wb, &r, 15, 7), "하위 99.0%");
    close(n(&wb, &r, 18, 7), 0.7886161351388266, 1e-10);
    close(n(&wb, &r, 18, 8), 1.6100112669075952, 1e-10);
    column(&wb, &r, 25, 2, &[0.6654978787122587, -0.28342899925130993], 1e-11);
    close(n(&wb, &r, 25, 3), 1.4756767856727575, 1e-11);
}

#[test]
fn regression_through_the_origin() {
    let mut wb = book(&[&X1, &X2, &Y]);
    let r = run(&mut wb, &options(regression(true), "C1:C8", "A1:B8"));
    column(&wb, &r, 4, 1, &[0.9994739652073895, 0.9992986202765194], 1e-12);
    close(n(&wb, &r, 11, 4), 5700.04482164112, 1e-10);
    close(n(&wb, &r, 16, 1), 0.0, 1e-15);
    assert_eq!(s(&wb, &r, 16, 2), "#N/A");
    column(&wb, &r, 17, 1, &[2.0163272861902994, 1.1176416142169572], 1e-12);
    column(&wb, &r, 17, 2, &[0.07350885785455251, 0.11350057997149866], 1e-12);
    column(&wb, &r, 17, 4, &[1.5520996354018295e-07, 6.323804623089213e-05], 1e-9);
}

/// NIST StRD Longley: six nearly collinear predictors.
#[test]
fn longley_certified_values() {
    let y = [60323.0, 61122.0, 60171.0, 61187.0, 63221.0, 63639.0, 64989.0, 63761.0, 66019.0, 67857.0, 68169.0, 66513.0, 68655.0, 69564.0, 69331.0, 70551.0];
    let x = [
        vec![83.0, 88.5, 88.2, 89.5, 96.2, 98.1, 99.0, 100.0, 101.2, 104.6, 108.4, 110.8, 112.6, 114.2, 115.7, 116.9],
        vec![234289.0, 259426.0, 258054.0, 284599.0, 328975.0, 346999.0, 365385.0, 363112.0, 397469.0, 419180.0, 442769.0, 444546.0, 482704.0, 502601.0, 518173.0, 554894.0],
        vec![2356.0, 2325.0, 3682.0, 3351.0, 2099.0, 1932.0, 1870.0, 3578.0, 2904.0, 2822.0, 2936.0, 4681.0, 3813.0, 3931.0, 4806.0, 4007.0],
        vec![1590.0, 1456.0, 1616.0, 1650.0, 3099.0, 3594.0, 3547.0, 3350.0, 3048.0, 2857.0, 2798.0, 2637.0, 2552.0, 2514.0, 2572.0, 2827.0],
        vec![107608.0, 108632.0, 109773.0, 110929.0, 112075.0, 113270.0, 115094.0, 116219.0, 117388.0, 118734.0, 120445.0, 121950.0, 123366.0, 125368.0, 127852.0, 130081.0],
        (1947..=1962).map(f64::from).collect(),
    ];
    let fit = least_squares(&y, &x, true).unwrap_or_else(|e| panic!("{e:?}"));
    let (a, factor) = fit.intercept.unwrap();
    let se = (fit.ss_residual / 9.0).sqrt();
    close(a, -3482258.63459582, 1e-9);
    close(factor * se, 890420.383607373, 1e-9);
    close(se, 304.854073561965, 1e-9);
    let certified = [15.0618722713733, -0.0358191792925910, -2.02022980381683, -1.03322686717359, -0.0511041056535807, 1829.15146461355];
    for (b, c) in fit.coefficients.iter().zip(certified) {
        close(*b, c, 1e-9);
    }
    close(fit.ss_regression / (fit.ss_regression + fit.ss_residual), 0.995479004577296, 1e-12);
}

#[test]
fn collinear_and_constant_columns_are_named() {
    let y = [1.0, 2.0, 4.0, 3.0, 5.0];
    let a = vec![0.1, 0.2, 0.3, 0.4, 0.5];
    let b = vec![3.0, 1.0, 4.0, 1.0, 5.0];
    let sum: Vec<f64> = a.iter().zip(&b).map(|(a, b)| a + b).collect();
    let fails = |x: &[Vec<f64>], intercept| least_squares(&y, x, intercept).err();
    assert_eq!(fails(&[a.clone(), b.clone(), sum], true), Some(Singular::Dependent { column: 2, of: vec![0, 1] }));
    assert_eq!(fails(&[a.clone(), vec![7.0; 5]], true), Some(Singular::Constant { column: 1 }));
    assert_eq!(fails(&[a.clone(), vec![0.0; 5]], false), Some(Singular::Constant { column: 1 }));
    // A large offset must not hide an exact dependency.
    let big: Vec<f64> = b.iter().map(|v| v + 1e9).collect();
    let twice: Vec<f64> = big.iter().map(|v| v * 2.0).collect();
    assert_eq!(fails(&[big, twice], true), Some(Singular::Dependent { column: 1, of: vec![0] }));

    let doubled: Vec<f64> = X1.iter().map(|v| v * 2.0).collect();
    let mut wb = book(&[&X1, &doubled, &Y]);
    let error = wb.analyze(0, &options(regression(false), "C1:C8", "A1:B8")).unwrap_err().to_string();
    assert!(error.contains("'X 2'") && error.contains("'X 1'") && error.contains("선형 결합"), "{error}");
}

#[test]
fn correlation_and_covariance_by_rows_with_labels() {
    let mut wb = Workbook::new().unwrap();
    for (row, values) in [["a", "1", "2", "3", "4"], ["b", "2", "4", "5", "9"]].iter().enumerate() {
        for (col, v) in values.iter().enumerate() {
            wb.set_input(0, row as i32 + 1, col as i32 + 1, v).unwrap();
        }
    }
    let mut o = options(T::Correlation, "A1:E2", "");
    (o.by_rows, o.labels) = (true, true);
    let r = run(&mut wb, &o);
    assert_eq!((s(&wb, &r, 0, 1), s(&wb, &r, 2, 0)), ("a".into(), "b".into()));
    close(n(&wb, &r, 1, 1), 1.0, 1e-15);
    close(n(&wb, &r, 2, 1), 11.0 / (5.0_f64 * 26.0).sqrt(), 1e-14);
    assert_eq!(at(&wb, &r, 1, 2), Scalar::Empty);
    o.tool = T::Covariance;
    o.output = Some("M10".into());
    let r = run(&mut wb, &o);
    // Population covariance (divided by n).
    column(&wb, &r, 1, 1, &[1.25, 2.75], 1e-15);
    close(n(&wb, &r, 2, 2), 6.5, 1e-15);
}

#[test]
fn moving_average_and_exponential_smoothing() {
    let mut wb = book(&[&[10.0, 20.0, 40.0, 30.0, 50.0, 60.0]]);
    let r = run(&mut wb, &options(T::MovingAverage { interval: 3, standard_errors: true }, "A1:A6", ""));
    assert_eq!((s(&wb, &r, 1, 0), s(&wb, &r, 3, 1)), ("#N/A".into(), "#N/A".into()));
    column(&wb, &r, 2, 0, &[70.0 / 3.0, 30.0, 40.0, 140.0 / 3.0], 1e-14);
    let squares = [40.0 - 70.0 / 3.0, 30.0 - 30.0, 50.0 - 40.0].map(|d: f64| d * d);
    close(n(&wb, &r, 4, 1), (squares.iter().sum::<f64>() / 3.0).sqrt(), 1e-14);

    let mut o = options(T::ExpSmoothing { damping: 0.3, standard_errors: true }, "A1:A6", "");
    o.output = Some("R1".into());
    let r = run(&mut wb, &o);
    assert_eq!((s(&wb, &r, 0, 0), s(&wb, &r, 3, 1)), ("#N/A".into(), "#N/A".into()));
    column(&wb, &r, 1, 0, &[10.0, 17.0, 33.1, 30.93, 44.279], 1e-14);
    let squares = [20.0 - 10.0, 40.0 - 17.0, 30.0 - 33.1].map(|d: f64| d * d);
    close(n(&wb, &r, 4, 1), (squares.iter().sum::<f64>() / 3.0).sqrt(), 1e-14);
}

#[test]
fn rank_and_percentile_with_ties() {
    let mut wb = book(&[&[5.0, 9.0, 5.0, 1.0]]);
    let r = run(&mut wb, &options(T::RankPercentile, "A1:A4", ""));
    column(&wb, &r, 1, 0, &[2.0, 1.0, 3.0, 4.0], 1e-15);
    column(&wb, &r, 1, 2, &[1.0, 2.0, 2.0, 4.0], 1e-15);
    column(&wb, &r, 1, 3, &[1.0, 1.0 / 3.0, 1.0 / 3.0, 0.0], 1e-15);
}

#[test]
fn distribution_tails_for_large_degrees_of_freedom() {
    use ironcalc_base::stats as d;
    close(d::f_right_tail(1.01, 5000.0, 200000.0), 0.309029836489547, 1e-8);
    close(d::t_two_tailed(2.5, 1e6), 0.012419489502163254, 1e-8);
    close(d::f_right_tail(30.0, 3.0, 100.0), 6.455009917181582e-14, 1e-10);
    close(d::f_right_tail(1000.0, 4.0, 20.0), 1.0173336527674357e-22, 1e-10);
    close(d::f_inverse_right(1e-6, 4.0, 20.0), 19.792096155041914, 1e-9);
}

#[test]
fn non_numeric_and_empty_cells_are_named() {
    let mut wb = book(&[&X1, &X2]);
    wb.set_input(0, 3, 2, "abc").unwrap();
    let error = wb.analyze(0, &options(T::Correlation, "A1:B8", "")).unwrap_err().to_string();
    assert!(error.contains("B3"), "{error}");
    wb.set_input(0, 3, 2, "").unwrap();
    let error = wb.analyze(0, &options(T::Covariance, "A1:B8", "")).unwrap_err().to_string();
    assert!(error.contains("빈 셀") && error.contains("B3"), "{error}");
    // A test of two independent samples leaves the empty cell out.
    let r = run(&mut wb, &options(T::TEqual { alpha: 0.05, difference: 0.0 }, "A1:A8", "B1:B8"));
    close(n(&wb, &r, 5, 2), 7.0, 1e-15);
}

#[test]
fn overwriting_needs_consent_and_undo_restores() {
    let mut wb = book(&[&X1]);
    wb.set_input(0, 2, 4, "keep").unwrap();
    let mut o = options(T::Correlation, "A1:A8", "");
    o.output = Some("C1".into());
    let r = wb.analyze(0, &o).unwrap();
    assert!(!r.written && r.overwritten == 1);
    assert_eq!(wb.value(0, 2, 4).unwrap(), Scalar::Text("keep".into()));
    o.overwrite = true;
    let r = run(&mut wb, &o);
    assert_eq!(wb.value(0, 2, 4).unwrap(), Scalar::Number(1.0));
    assert_eq!(r.overwritten, 1);
    wb.undo().unwrap();
    assert_eq!(wb.value(0, 2, 4).unwrap(), Scalar::Text("keep".into()));
    // Over the input: refused.
    o.output = Some("A1".into());
    assert!(wb.analyze(0, &o).is_err());
}

#[test]
fn new_sheet_output_and_protection() {
    let mut wb = book(&[&X1]);
    let mut o = options(T::RankPercentile, "Sheet1!$A$1:$A$8", "");
    o.output = None;
    let r = run(&mut wb, &o);
    assert_eq!((r.sheet, r.range.r0, r.range.c0, wb.sheet_names().len()), (1, 1, 1, 2));
    assert_eq!(wb.value(1, 2, 2).unwrap(), Scalar::Number(15.0));
    wb.undo().unwrap();
    assert_eq!(wb.sheet_names().len(), 1);
    wb.protect_sheet(0, None, Default::default()).unwrap();
    o.output = Some("C1".into());
    assert!(wb.analyze(0, &o).is_err());
}
