#![allow(clippy::unwrap_used)]
//! The FORECAST.ETS family. The model itself is tested in `ets.rs`; expected
//! values here follow from exact lines and seasons, not from Excel.
use crate::cell::CellValue;
use crate::test::util::new_empty_model;
use crate::Model;

fn number(model: &Model, cell: &str) -> f64 {
    match model.get_cell_value_by_ref(&format!("Sheet1!{cell}")) {
        Ok(CellValue::Number(v)) => v,
        other => panic!("{cell}: {other:?}"),
    }
}

fn assert_close(model: &Model, cell: &str, expected: f64) {
    let v = number(model, cell);
    assert!((v - expected).abs() < 1e-6, "{cell}: {v} != {expected}");
}

/// A: 1 to 16, B: a line with a season of four.
fn seasonal() -> Model<'static> {
    let mut model = new_empty_model();
    for i in 1..=16 {
        let season = [10, -4, -9, 3][(i % 4) as usize];
        model._set(&format!("A{i}"), &i.to_string());
        model._set(&format!("B{i}"), &(100 + 2 * i + season).to_string());
    }
    model
}

#[test]
fn seasonal_history() {
    let mut model = seasonal();
    model._set("D1", "=FORECAST.ETS(17,B1:B16,A1:A16)");
    model._set("D2", "=FORECAST.ETS(20,B1:B16,A1:A16,4,1,1)");
    model._set("D3", "=FORECAST.ETS.SEASONALITY(B1:B16,A1:A16)");
    model._set("D4", "=FORECAST.ETS.CONFINT(20,B1:B16,A1:A16,0.95,4)");
    model._set("D5", "=FORECAST.ETS.STAT(B1:B16,A1:A16,8)");
    model._set("D6", "=FORECAST.ETS.STAT(B1:B16,A1:A16,7)");
    model.evaluate();
    assert_close(&model, "D1", 100.0 + 34.0 - 4.0);
    assert_close(&model, "D2", 100.0 + 40.0 + 10.0);
    assert_close(&model, "D3", 4.0);
    assert_close(&model, "D4", 0.0);
    assert_close(&model, "D5", 1.0);
    assert_close(&model, "D6", 0.0);
}

#[test]
fn interval_widens_with_level_and_distance() {
    let mut model = new_empty_model();
    for (i, v) in [10, 14, 11, 17, 15, 21, 16, 22, 24, 21].iter().enumerate() {
        model._set(&format!("A{}", i + 1), &(i + 1).to_string());
        model._set(&format!("B{}", i + 1), &v.to_string());
    }
    model._set("D1", "=FORECAST.ETS.CONFINT(11,B1:B10,A1:A10,0.8,0)");
    model._set("D2", "=FORECAST.ETS.CONFINT(11,B1:B10,A1:A10,,0)");
    model._set("D3", "=FORECAST.ETS.CONFINT(15,B1:B10,A1:A10,0.95,0)");
    model._set("D4", "=FORECAST.ETS.CONFINT(11,B1:B10,A1:A10,0.95,0)");
    model.evaluate();
    let (a, b, c) = (number(&model, "D1"), number(&model, "D2"), number(&model, "D3"));
    assert!(0.0 < a && a < b && b < c, "{a} {b} {c}");
    assert_close(&model, "D4", b);
    // 80% and 95% normal quantiles.
    assert!((a / b - 1.2815515655446004 / 1.959963984540054).abs() < 1e-6);
}

#[test]
fn a_changed_value_changes_the_forecast() {
    let mut model = seasonal();
    model._set("D1", "=FORECAST.ETS(17,B1:B16,A1:A16,0)");
    model.evaluate();
    let before = number(&model, "D1");
    model._set("B16", "500");
    model.evaluate();
    assert!((number(&model, "D1") - before).abs() > 1e-6);
}

#[test]
fn errors() {
    let mut model = seasonal();
    model._set("D1", "=FORECAST.ETS(15,B1:B16,A1:A16)");
    model._set("D2", "=FORECAST.ETS(17,B1:B15,A1:A16)");
    model._set("D3", "=FORECAST.ETS(17,B1:B16,A1:A16,8761)");
    model._set("D4", "=FORECAST.ETS(17,B1:B16,A1:A16,-1)");
    model._set("D5", "=FORECAST.ETS(17,B1:B16,A1:A16,9)");
    model._set("D6", "=FORECAST.ETS.CONFINT(17,B1:B16,A1:A16,1)");
    model._set("D7", "=FORECAST.ETS.STAT(B1:B16,A1:A16,9)");
    model._set("D8", "=FORECAST.ETS(17,B1:B16,B1:B16)");
    model.evaluate();
    for cell in ["D1", "D3", "D4", "D5", "D6", "D7", "D8"] {
        assert_eq!(model._get_text(cell), "#NUM!", "{cell}");
    }
    assert_eq!(model._get_text("D2"), "#N/A");
}
