#![allow(clippy::unwrap_used)]

//! The intersection operator (a space between two references) and the union
//! operator (references in parentheses separated by commas), as in Apache POI's
//! Intersection-52111-xssf.xlsx and 61063.xlsx.

use crate::test::util::new_empty_model;

#[test]
fn intersection_of_ranges() {
    let mut model = new_empty_model();
    model.new_sheet();
    model._set("D3", "4");
    model._set("Sheet2!E11", "5");
    model._set("Sheet2!F12", "6");
    model._set("A1", "=(C2:D3 D3:E4)");
    model._set("A2", "=Sheet2!E:E Sheet2!11:11");
    model._set("A3", "=SUM(Sheet2!E:F Sheet2!11:12)");
    model._set("A4", "=A1:A2 C1:C2");
    model._set("A5", "=Sheet1!D3 Sheet2!D3");
    model._set("A6", "=SUM(C2:D3 D3:E4) + 1");
    model._set("A7", "=-D:D 3:3");
    model.evaluate();
    assert_eq!(model._get_text("A1"), "4");
    assert_eq!(model._get_text("A2"), "5");
    assert_eq!(model._get_text("A3"), "11");
    assert_eq!(model._get_text("A4"), "#NULL!");
    assert_eq!(model._get_text("A5"), "#VALUE!");
    assert_eq!(model._get_text("A6"), "5");
    assert_eq!(model._get_text("A7"), "-4");
    assert_eq!(model._get_formula("A1"), "=C2:D3 D3:E4");
    assert_eq!(model._get_formula("A2"), "=Sheet2!E:E Sheet2!11:11");
    assert_eq!(model._get_formula("A6"), "=SUM(C2:D3 D3:E4)+1");
}

#[test]
fn spaces_that_are_not_intersections() {
    let mut model = new_empty_model();
    model._set("B1", "2");
    model._set("A1", "=B1 + 1");
    model._set("A2", "=SUM( B1 , B1 )");
    model._set("A3", "=B1 &\"x\"");
    model.evaluate();
    assert_eq!(model._get_text("A1"), "3");
    assert_eq!(model._get_text("A2"), "4");
    assert_eq!(model._get_text("A3"), "2x");
}

#[test]
fn union_as_argument() {
    let mut model = new_empty_model();
    model._set("A1", "2");
    model._set("B1", "1");
    model._set("B2", "2");
    model._set("B3", "3");
    model._set("C1", "=RANK(A1,(B1,B2,B3),1)");
    model._set("C2", "=SUM((B1,B2:B3),10)");
    model._set("C3", "=COUNT((B1:B3,A1))");
    model._set("C4", "=MAX((B1,A1:A2))");
    model._set("C5", "=COUNT({1,2,\"a\",TRUE})");
    model.evaluate();
    assert_eq!(model._get_text("C1"), "2");
    assert_eq!(model._get_text("C2"), "16");
    assert_eq!(model._get_text("C3"), "4");
    assert_eq!(model._get_text("C4"), "2");
    assert_eq!(model._get_text("C5"), "2");
    assert_eq!(model._get_formula("C1"), "=RANK(A1,(B1,B2,B3),1)");
    assert_eq!(model._get_formula("C2"), "=SUM((B1,B2:B3),10)");
}

#[test]
fn union_follows_inserted_rows() {
    let mut model = new_empty_model();
    model._set("B1", "1");
    model._set("B2", "2");
    model._set("C5", "=SUM((B1,B2))");
    model.evaluate();
    model.insert_rows(0, 2, 1).unwrap();
    model.evaluate();
    assert_eq!(model._get_formula("C6"), "=SUM((B1,B3))");
    assert_eq!(model._get_text("C6"), "3");
}

#[test]
fn union_alone_is_value_error() {
    let mut model = new_empty_model();
    model._set("B1", "1");
    model._set("B2", "2");
    model._set("C1", "=(B1,B2)");
    model._set("C2", "=((B1,B2))");
    model._set("C3", "=(B1,B2)+1");
    model._set("C4", "=SUM((B1,B2))");
    model.evaluate();
    assert_eq!(model._get_text("C1"), "#VALUE!");
    assert_eq!(model._get_text("C2"), "#VALUE!");
    assert_eq!(model._get_text("C3"), "#VALUE!");
    assert_eq!(model._get_text("C4"), "3");
    // Nothing spilled next to the cell.
    assert_eq!(model._get_text("D1"), "");
    assert_eq!(model._get_formula("C1"), "=(B1,B2)");
}
