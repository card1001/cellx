#![allow(clippy::unwrap_used)]
use std::sync::Arc;

use crate::pivot::{PivotLayout, PivotLine, PivotTableLookup};
use crate::test::util::new_empty_model;

fn line(offset: i32, items: &[(&str, &str)], data: Option<usize>) -> PivotLine {
    PivotLine {
        offset,
        items: items.iter().map(|(f, i)| (f.to_string(), i.to_string())).collect(),
        data,
    }
}

// The pivot of Apache POI's 54436.xlsx: A8:B11, Category on rows, Sum of Score.
//   A8 Row Labels | B8 Sum of Score
//   A9 Category 1 | 3
//   A10 Category 2 | 12
//   A11 Grand Total | 15
fn poi_54436() -> PivotTableLookup {
    PivotTableLookup {
        sheet: 0,
        row: 8,
        column: 1,
        height: 4,
        width: 2,
        layout: Arc::new(PivotLayout {
            data_fields: vec![vec!["Sum of Score".into(), "Score".into()]],
            row_fields: vec!["Category".into()],
            column_fields: vec![],
            rows: vec![
                line(1, &[("Category", "Category 1")], None),
                line(2, &[("Category", "Category 2")], None),
                line(3, &[], None),
            ],
            columns: vec![line(1, &[], None)],
        }),
    }
}

#[test]
fn getpivotdata_finds_items_subtotals_and_the_grand_total() {
    let mut model = new_empty_model();
    model._set("A8", "Row Labels");
    model._set("B8", "Sum of Score");
    model._set("A9", "Category 1");
    model._set("B9", "3");
    model._set("A10", "Category 2");
    model._set("B10", "12");
    model._set("A11", "Grand Total");
    model._set("B11", "15");
    model.set_pivot_tables(vec![poi_54436()]);
    model._set("D1", r#"=GETPIVOTDATA("Sum of Score",A8, "Category", "Category 1")"#);
    model._set("D2", r#"=GETPIVOTDATA("score",$B$10,"category","CATEGORY 2")"#);
    model._set("D3", r#"=GETPIVOTDATA("Sum of Score",A8)"#);
    model._set("D4", r#"=GETPIVOTDATA("Sum of Score",A8,"Category","Category 3")"#);
    model._set("D5", r#"=GETPIVOTDATA("Sum of Score",C8,"Category","Category 1")"#);
    model._set("D6", r#"=GETPIVOTDATA("Count of Score",A8)"#);
    model._set("D7", r#"=GETPIVOTDATA("Sum of Score",A8,"Question","Q1")"#);
    model._set("D8", r#"=GETPIVOTDATA("Sum of Score",A8,"Category")"#);
    model.evaluate();
    assert_eq!(model._get_text("D1"), *"3");
    assert_eq!(model._get_text("D2"), *"12");
    assert_eq!(model._get_text("D3"), *"15");
    assert_eq!(model._get_text("D4"), *"#REF!");
    assert_eq!(model._get_text("D5"), *"#REF!");
    assert_eq!(model._get_text("D6"), *"#REF!");
    assert_eq!(model._get_text("D7"), *"#REF!");
    assert_eq!(model._get_text("D8"), *"#ERROR!");
    assert_eq!(model._get_formula("D1"), *r#"=GETPIVOTDATA("Sum of Score",A8,"Category","Category 1")"#);
}

#[test]
fn getpivotdata_with_a_column_field_and_two_value_fields() {
    // A1 caption | B1..; rows: Region (East, West) ; columns: Year (2024) × [Sum, Count] + totals
    let mut model = new_empty_model();
    for (cell, v) in [("B3", "10"), ("C3", "2"), ("D3", "10"), ("E3", "2"), ("B4", "5"), ("C4", "1"), ("D4", "5"), ("E4", "1"), ("B5", "15"), ("C5", "3"), ("D5", "15"), ("E5", "3")] {
        model._set(cell, v);
    }
    let layout = PivotLayout {
        data_fields: vec![vec!["Sum of Sales".into(), "Sales".into()], vec!["Count of Orders".into(), "Orders".into()]],
        row_fields: vec!["Region".into()],
        column_fields: vec!["Year".into()],
        rows: vec![line(2, &[("Region", "East")], None), line(3, &[("Region", "West")], None), line(4, &[], None)],
        columns: vec![
            line(1, &[("Year", "2024")], Some(0)),
            line(2, &[("Year", "2024")], Some(1)),
            line(3, &[], Some(0)),
            line(4, &[], Some(1)),
        ],
    };
    model.set_pivot_tables(vec![PivotTableLookup { sheet: 0, row: 1, column: 1, height: 5, width: 5, layout: Arc::new(layout) }]);
    model._set("G1", r#"=GETPIVOTDATA("Sales",A1,"Region","West","Year",2024)"#);
    model._set("G2", r#"=GETPIVOTDATA("Orders",A1,"Year","2024","Region","East")"#);
    model._set("G3", r#"=GETPIVOTDATA("Orders",A1)"#);
    model._set("G4", r#"=GETPIVOTDATA("Sales",A1,"Region","East")"#);
    model._set("G5", r#"=GETPIVOTDATA("Sales",A1,"Year",2025)"#);
    model.evaluate();
    assert_eq!(model._get_text("G1"), *"5");
    assert_eq!(model._get_text("G2"), *"2");
    assert_eq!(model._get_text("G3"), *"3");
    assert_eq!(model._get_text("G4"), *"10");
    assert_eq!(model._get_text("G5"), *"#REF!");
}
