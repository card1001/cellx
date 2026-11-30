#![allow(clippy::unwrap_used)]

//! Iterative calculation (`<calcPr iterate="1"/>`, Excel's "Enable iterative
//! calculation"): circular references are calculated again and again, each
//! read that closes a loop giving the previous value, until nothing changes
//! by more than the maximum change or the maximum number of iterations is
//! reached. As in Apache POI's 57535.xlsx.

use crate::test::util::new_empty_model;
use crate::types::Iteration;

#[test]
fn loops_are_circular_without_iteration() {
    let mut model = new_empty_model();
    model._set("A1", "=A1+1");
    model.evaluate();
    assert_eq!(model._get_text("A1"), "#CIRC!");
}

#[test]
fn a_loop_converges() {
    let mut model = new_empty_model();
    model.workbook.settings.iteration = Some(Iteration::default());
    model._set("D4", "5");
    model._set("E4", "=D4+1");
    model._set("E5", "=0.1*(E4+E6)");
    model._set("E6", "=E4+E5");
    model._set("F1", "=E5*3");
    model.evaluate();
    let e5: f64 = model._get_text("E5").parse().unwrap();
    let e6: f64 = model._get_text("E6").parse().unwrap();
    assert!((e5 - 4.0 / 3.0).abs() < 0.001, "{e5}");
    assert!((e6 - 22.0 / 3.0).abs() < 0.001, "{e6}");
    let f1: f64 = model._get_text("F1").parse().unwrap();
    assert!((f1 - 3.0 * e5).abs() < 1e-9, "{f1}");
}

#[test]
fn turning_iteration_on_after_circ() {
    let mut model = new_empty_model();
    model._set("A1", "=A1+1");
    model.evaluate();
    assert_eq!(model._get_text("A1"), "#CIRC!");
    model.workbook.settings.iteration = Some(Iteration { count: 5, delta: 0.001 });
    model.evaluate();
    assert_eq!(model._get_text("A1"), "5");
}

#[test]
fn iterations_stop_at_the_maximum() {
    let mut model = new_empty_model();
    model.workbook.settings.iteration = Some(Iteration { count: 100, delta: 0.001 });
    model._set("A1", "=A1+1");
    model.evaluate();
    assert_eq!(model._get_text("A1"), "100");
    model.workbook.settings.iteration = Some(Iteration { count: 10, delta: 0.001 });
    model.evaluate();
    assert_eq!(model._get_text("A1"), "110");
}
