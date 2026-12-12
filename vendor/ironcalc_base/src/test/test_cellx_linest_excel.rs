#![allow(clippy::unwrap_used)]
//! LINEST, LOGEST, TREND and GROWTH against Excel's saved values in IronCalc's
//! LINEST_LOGEST_issue_1599.xlsx, TREND_GROWTH_issue_1803.xlsx and
//! LINEST_cubic.xlsx.
use crate::test::util::new_empty_model;

fn number(model: &crate::Model, cell: &str) -> f64 {
    match model.get_cell_value_by_ref(&format!("Sheet1!{cell}")) {
        Ok(crate::cell::CellValue::Number(v)) => v,
        other => panic!("{cell}: {other:?}"),
    }
}

fn assert_close(model: &crate::Model, cell: &str, expected: f64) {
    let v = number(model, cell);
    let d = (v - expected).abs();
    assert!(
        d <= 1e-9 || d <= 1e-9 * expected.abs(),
        "{cell}: {v} != {expected}"
    );
}

fn assert_row(model: &crate::Model, cells: &[&str], expected: &[f64]) {
    for (c, e) in cells.iter().zip(expected) {
        assert_close(model, c, *e);
    }
}

#[test]
fn linest_takes_rows_and_2d_blocks() {
    let mut model = new_empty_model();
    model._set("A1", "=LINEST({2,4,7},{1,2,3})");
    model._set("A2", "=LINEST({2,4;7,9},{1,2;3,4})");
    model._set("A3", "=LINEST({2,4,7,12},{1,2,3,4;10,15,25,30})");
    model._set("A4", "=LINEST({2;4;7},{1,2,3})");
    model._set("A5", "=LINEST({2,4;7,9},{1,2,3;4,5,6})");
    model._set("A6", "=LINEST({2;4;7},{1;2})");
    model.evaluate();
    assert_row(
        &model,
        &["A1", "B1"],
        &[2.4999999999999996, -0.6666666666666661],
    );
    assert_row(
        &model,
        &["A2", "B2"],
        &[2.4000000000000004, -0.5000000000000009],
    );
    assert_row(
        &model,
        &["A3", "B3", "C3"],
        &[-0.0999999999999999, 3.999999999999999, -1.7500000000000004],
    );
    assert_eq!(model._get_text("A4"), "#REF!");
    assert_eq!(model._get_text("A5"), "#REF!");
    assert_eq!(model._get_text("A6"), "#REF!");
}

#[test]
fn linest_logical_arguments() {
    let mut model = new_empty_model();
    model._set("A1", r#"=LINEST({2;4;7},{1;2;3},"FALSE","TRUE")"#);
    // Z1 is empty: FALSE, not the default.
    model._set("D1", "=LINEST({2;4;7},{1;2;3},Z1,Z1)");
    model._set("F1", r#"=LINEST({2;4;7},{1;2;3},"abc",TRUE)"#);
    model._set("G1", "=LINEST({2;4;7}, , , TRUE)");
    model._set("I1", "=LINEST({2;4;7},{1;2;3},{FALSE,TRUE},{TRUE;FALSE})");
    model.evaluate();
    assert_row(&model, &["A1", "B1"], &[2.2142857142857144, 0.0]);
    assert_eq!(model._get_text("B2"), "#N/A");
    assert_row(&model, &["A4", "B4"], &[384.40000000000043, 2.0]);
    assert_row(&model, &["D1", "E1"], &[2.2142857142857144, 0.0]);
    assert_eq!(model._get_text("D2"), "");
    assert_eq!(model._get_text("F1"), "#VALUE!");
    assert_row(
        &model,
        &["G1", "H1", "G2", "H2", "G3", "H3", "G4", "H4", "G5", "H5"],
        &[
            2.4999999999999996,
            -0.6666666666666661,
            0.28867513459481325,
            0.6236095644623244,
            0.9868421052631579,
            0.4082482904638636,
            74.99999999999979,
            1.0,
            12.499999999999998,
            0.16666666666666713,
        ],
    );
    // An array of logical values gives the top-left value for each entry.
    assert_row(
        &model,
        &["I1", "J1", "I2", "J2"],
        &[
            2.2142857142857144,
            2.4999999999999996,
            2.2142857142857144,
            2.4999999999999996,
        ],
    );
}

#[test]
fn linest_data_must_be_numbers() {
    let mut model = new_empty_model();
    model._set("A1", "1");
    model._set("A2", "2");
    model._set("B1", "3");
    model._set("B2", "5");
    // Row 3 is empty.
    model._set("C1", "=LINEST(B1:B3,A1:A3)");
    model._set("C2", r#"=LINEST({2;"a";7},{1;2;3})"#);
    model._set("C3", "=LINEST({5},{1})");
    model.evaluate();
    assert_eq!(model._get_text("C1"), "#VALUE!");
    assert_eq!(model._get_text("C2"), "#VALUE!");
    assert_row(&model, &["C3", "D3"], &[0.0, 5.0]);
}

#[test]
fn linest_perfect_fits_and_no_degrees_of_freedom() {
    let mut model = new_empty_model();
    model._set("A1", "=LINEST({10,20,30,40},{1,2,3,4},TRUE,TRUE)");
    model._set("D1", "=LINEST({2;4;7},{1,10;2,15;3,25},TRUE,TRUE)");
    model._set("H1", "=LINEST({5;5;5},{1;2;3},TRUE,TRUE)");
    model.evaluate();
    assert_row(
        &model,
        &["A1", "B1", "A2", "B2", "A3", "B3"],
        &[10.0, 0.0, 0.0, 0.0, 1.0, 0.0],
    );
    assert_eq!(model._get_text("A4"), "#NUM!");
    assert_row(&model, &["B4", "A5", "B5"], &[2.0, 500.0, 0.0]);
    assert_row(
        &model,
        &["D1", "E1", "F1", "D2", "E2", "F2", "D3", "E3"],
        &[
            0.20000000000000007,
            0.9999999999999992,
            -1.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
        ],
    );
    assert_eq!(model._get_text("D4"), "#NUM!");
    assert_row(&model, &["E4", "D5", "E5"], &[0.0, 12.666666666666666, 0.0]);
    assert_row(&model, &["H1", "I1", "H3"], &[0.0, 5.0, 1.0]);
    assert_eq!(model._get_text("H4"), "#NUM!");
}

#[test]
fn linest_leaves_out_collinear_and_constant_columns() {
    let mut model = new_empty_model();
    // x and 2x: Excel keeps the larger column.
    model._set("A1", "=LINEST({3;5;7;10},{1,2;2,4;3,6;4,8},TRUE,TRUE)");
    model._set("E1", "=LINEST({3;5;7;10},{2,1;4,2;6,3;8,4},TRUE,TRUE)");
    // Constant columns: 0 coefficient, but they count as a variable.
    model._set("I1", "=LINEST({2;4;7;8},{3;3;3;3},TRUE,TRUE)");
    model._set("L1", "=LINEST({2;4;7;8},{0;0;0;0},FALSE,TRUE)");
    model._set("O1", "=LINEST({2;4;7;8},{3,1;3,2;3,3;3,4},TRUE,TRUE)");
    model._set("A7", "=LINEST({2;4;7},{1;1;1})");
    model.evaluate();
    assert_row(&model, &["A1", "B1", "C1", "B2"], &[1.15, 0.0, 0.5, 0.0]);
    assert_row(
        &model,
        &["B3", "A4", "B4", "A5", "B5"],
        &[
            0.3872983346207417,
            176.33333333333331,
            2.0,
            26.45,
            0.30000000000000004,
        ],
    );
    assert_row(&model, &["E1", "F1", "G1"], &[0.0, 1.15, 0.5]);
    assert_row(
        &model,
        &["I1", "J1", "J2", "I3", "J3", "I4", "J4", "I5", "J5"],
        &[
            0.0,
            5.25,
            1.685312368013057,
            0.0012210012210012557,
            3.370624736026114,
            0.002444987775061194,
            2.0,
            0.027777777777778567,
            22.72222222222222,
        ],
    );
    assert_row(
        &model,
        &["L1", "L3", "M3", "L4", "M4", "L5", "M5"],
        &[
            0.0,
            0.03007518796992481,
            6.557438524302,
            0.09302325581395349,
            3.0,
            4.0,
            129.0,
        ],
    );
    assert_row(
        &model,
        &["P1", "Q1", "O2", "Q2", "O3", "P3", "O4", "P4", "O5", "P5"],
        &[
            0.0,
            8.881784197001252e-16,
            0.23064498501665123,
            0.6316473053453047,
            0.9883083276673997,
            0.5157378651666527,
            42.26548176994606,
            1.0,
            22.484014454433343,
            0.2659855455666564,
        ],
    );
    assert_row(&model, &["A7", "B7"], &[0.0, 4.333333333333333]);
}

/// LINEST_cubic.xlsx Sheet4: y on (m + x), (m + x)², (m + x)³ for x = 0..29.
/// From m = 7000 Excel drops the linear column as collinear.
#[test]
fn linest_cubic_near_collinear() {
    let y = [
        0.0,
        5.3,
        11.2,
        10.7,
        17.8,
        18.5,
        26.799999999999997,
        28.7,
        38.2,
        48.3,
        52.0,
        63.3,
        68.19999999999999,
        80.69999999999999,
        86.8,
        100.5,
        114.8,
        122.7,
        138.2,
        147.3,
        164.0,
        174.29999999999998,
        192.2,
        210.7,
        222.79999999999998,
        242.5,
        255.79999999999998,
        276.7,
        291.2,
        313.29999999999995,
    ];
    // The powers are entered as values: `^` (powf) can be one unit in the last
    // place off from Excel for (1000000 + x)^3, which this fit magnifies.
    let cases: [(f64, [f64; 4]); 5] = [
        (
            3000.0,
            [
                1.9116514187288916e-05,
                0.1236784802542601,
                -1256.1130442278377,
                2139089.421302204,
            ],
        ),
        (
            5000.0,
            [
                1.911651443584538e-05,
                0.008979391391373144,
                -1521.4287762474887,
                4993097.285936274,
            ],
        ),
        (
            7000.0,
            [
                2.811286979646702e-05,
                -0.2950345482295456,
                0.0,
                4813981.007154942,
            ],
        ),
        (
            45000.0,
            [
                4.39028767101196e-06,
                -0.29632112430095997,
                0.0,
                199985315.1985876,
            ],
        ),
        (
            1000000.0,
            [
                1.9769935266783768e-07,
                -0.2965479818344073,
                0.0,
                98848629169.08429,
            ],
        ),
    ];
    for (m, expected) in cases {
        let mut model = new_empty_model();
        for (i, yi) in y.iter().enumerate() {
            let x = m + i as f64;
            model._set(&format!("A{}", i + 1), &x.to_string());
            model._set(&format!("B{}", i + 1), &(x * x).to_string());
            model._set(&format!("C{}", i + 1), &(x * x * x).to_string());
            model._set(&format!("D{}", i + 1), &yi.to_string());
        }
        model._set("F1", "=LINEST(D1:D30,A1:C30,TRUE,TRUE)");
        model.evaluate();
        assert_row(&model, &["F1", "G1", "H1", "I1"], &expected);
        let df = if m < 6000.0 { 26.0 } else { 27.0 };
        assert_close(&model, "G4", df);
    }
}

#[test]
fn linest_near_constant_column() {
    let mut model = new_empty_model();
    model._set(
        "A1",
        "=LINEST({1;2;4;7},{1000000;1000000.0000001;1000000.0000002;1000000.0000003},TRUE,TRUE)",
    );
    model.evaluate();
    assert_row(
        &model,
        &["A1", "B1"],
        &[19999847.711292196, -19999847711291.695],
    );
}

#[test]
fn logest_rows_and_dropped_columns() {
    let mut model = new_empty_model();
    model._set("A1", "=LOGEST({2,4,7},{1,2,3},TRUE,TRUE)");
    model._set("D1", "=LOGEST({2,4,7},{1,1,1})");
    model._set("D2", "=LOGEST({2;4;7},{1,2,3})");
    model.evaluate();
    assert_row(
        &model,
        &["A1", "B1", "A2", "B2", "A3", "B3", "A4", "B4"],
        &[
            1.8708286933869704,
            1.0931035330127938,
            0.03854719273851683,
            0.083271453596626,
            0.9962271801011228,
            0.0545139627622202,
            264.0537334945616,
            1.0,
        ],
    );
    assert_row(&model, &["D1", "E1"], &[1.0, 3.8258623655447774]);
    assert_eq!(model._get_text("D2"), "#REF!");
}

#[test]
fn trend_shapes_and_arguments() {
    let mut model = new_empty_model();
    model._set("A1", "=TREND({2,4,7},{1,2,3},4)");
    model._set("A2", "=TREND({2;4;7},{1;2;3},4,)");
    model._set("A3", "=TREND({2;4;7},{1;2;3},{4,5})");
    model._set("A4", "=TREND({2,4,7},{1,2,3},{4;5})");
    model._set("A6", "=TREND({2;4;7},{1,10;2,15;3,25},{4,30;5,35})");
    model._set("A8", "=TREND({2,4,7},{1,2,3;10,15,25},{4;30})");
    model._set("A9", "=TREND({2;4;7},{1,10;2,15;3,25},{4})");
    model._set("A10", r#"=TREND({2;4;7},{1;2;3},4,"FALSE")"#);
    model._set("A11", r#"=TREND({2;#DIV/0!;7},{1;2;3},4,"abc")"#);
    model._set("A12", "=TREND({2;4;7},{1;2;3},Z1)");
    model._set("A13", "=TREND({2;4;7},{1;2;3},4,{TRUE,FALSE})");
    model._set("A14", r#"=TREND({2;4;7},{1;2;3},4,{TRUE,"abc"})"#);
    model._set("A15", "=TREND({2},{1})");
    model._set("A16", "=TREND({2,4,7},{1,2,3})");
    model.evaluate();
    assert_close(&model, "A1", 9.333333333333332);
    assert_close(&model, "A2", 9.333333333333332);
    assert_row(
        &model,
        &["A3", "B3"],
        &[9.333333333333332, 11.833333333333332],
    );
    assert_row(
        &model,
        &["A4", "A5"],
        &[9.333333333333332, 11.833333333333332],
    );
    assert_row(&model, &["A6", "A7"], &[8.999999999999998, 11.0]);
    assert_close(&model, "A8", 8.999999999999998);
    assert_eq!(model._get_text("A9"), "#REF!");
    assert_close(&model, "A10", 8.857142857142858);
    assert_eq!(model._get_text("A11"), "#VALUE!");
    assert_eq!(model._get_text("A12"), "#VALUE!");
    assert_row(
        &model,
        &["A13", "B13"],
        &[9.333333333333332, 8.857142857142858],
    );
    assert_close(&model, "A14", 9.333333333333332);
    assert_eq!(model._get_text("B14"), "#VALUE!");
    assert_close(&model, "A15", 2.0);
    assert_row(
        &model,
        &["A16", "B16", "C16"],
        &[1.8333333333333335, 4.333333333333333, 6.833333333333332],
    );
}

#[test]
fn growth_shapes() {
    let mut model = new_empty_model();
    model._set("A1", "=GROWTH({2,4,7},{1,2,3;10,15,25},{4,5;30,35})");
    model._set("A2", "=GROWTH({2;4;7},{0;0;0},4,FALSE)");
    model._set("A3", "=GROWTH({2;4;7},{1;2;3},4,Z1)");
    model._set("A4", "=GROWTH({5},{1},2)");
    model._set("A5", "=GROWTH({2,4,7},{1,2,3;10,15,25},{4,5})");
    model.evaluate();
    assert_row(
        &model,
        &["A1", "B1"],
        &[13.999999999999995, 27.999999999999982],
    );
    assert_close(&model, "A2", 1.0);
    assert_close(&model, "A3", 14.269626292980513);
    assert_close(&model, "A4", 4.999999999999999);
    assert_eq!(model._get_text("A5"), "#REF!");
}
