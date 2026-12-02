#![allow(clippy::unwrap_used)]

use crate::test::util::new_empty_model;

// SWITCH with a range or array to compare gives one result for each value
// (Excel 365 lifts the expression like other scalar arguments).

#[test]
fn switch_range_expression_spills() {
    let mut model = new_empty_model();
    model._set("A1", "1");
    model._set("A2", "2");
    model._set("A3", "'x");
    model._set("C1", r#"=SWITCH(A1:A3,1,"a",2,"b","other")"#);
    model.evaluate();
    assert_eq!(model._get_text("C1"), "a");
    assert_eq!(model._get_text("C2"), "b");
    assert_eq!(model._get_text("C3"), "other");
}

#[test]
fn switch_array_without_default_is_na_per_value() {
    let mut model = new_empty_model();
    model._set("A1", r#"=SWITCH({1,5,2},1,"one",2,"two")"#);
    model.evaluate();
    assert_eq!(model._get_text("A1"), "one");
    assert_eq!(model._get_text("B1"), "#N/A");
    assert_eq!(model._get_text("C1"), "two");
}

#[test]
fn switch_array_errors_stay_in_place() {
    let mut model = new_empty_model();
    model._set("A1", r#"=SWITCH({1;#DIV/0!},1,"one","no")"#);
    model.evaluate();
    assert_eq!(model._get_text("A1"), "one");
    assert_eq!(model._get_text("A2"), "#DIV/0!");
}

#[test]
fn switch_array_result_takes_the_same_place() {
    let mut model = new_empty_model();
    model._set("A1", "1");
    model._set("A2", "1");
    model._set("A3", "9");
    model._set("B1", "10");
    model._set("B2", "20");
    model._set("B3", "30");
    model._set("D1", "=SWITCH(A1:A3,1,B1:B3,0)");
    model.evaluate();
    assert_eq!(model._get_text("D1"), "10");
    assert_eq!(model._get_text("D2"), "20");
    assert_eq!(model._get_text("D3"), "0");
}

#[test]
fn switch_scalar_unchanged() {
    let mut model = new_empty_model();
    model._set("A1", "2");
    model._set("B1", r#"=SWITCH(A1,1,"one",2,"two")"#);
    model._set("B2", r#"=SWITCH(A1,1,"one")"#);
    model.evaluate();
    assert_eq!(model._get_text("B1"), "two");
    assert_eq!(model._get_text("B2"), "#N/A");
}
