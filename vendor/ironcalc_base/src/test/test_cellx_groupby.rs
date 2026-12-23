#![allow(clippy::unwrap_used)]

//! GROUPBY and PIVOTBY. The first three tests are the examples of
//! bettersolutions.com (GROUPBY and PIVOTBY pages); the layouts and the
//! data-sheet version are tested in `crates/cellx-core/tests/groupby.rs`.

use crate::test::util::new_empty_model;
use crate::Model;

fn grid(model: &Model, rows: i32, columns: i32) -> Vec<String> {
    (1..=rows)
        .map(|r| {
            let row: Vec<String> = (0..columns)
                .map(|c| model._get_text(&format!("{}{r}", char::from(b'F' + c as u8))))
                .collect();
            row.join("|")
        })
        .collect()
}

fn evaluated(cells: &[(&str, &str)], formula: &str) -> Model<'static> {
    let mut model = new_empty_model();
    for (cell, value) in cells {
        model._set(cell, value);
    }
    model._set("F1", formula);
    model.evaluate();
    model
}

const LIST: &[(&str, &str)] = &[
    ("B1", "one"), ("B2", "one"), ("B3", "two"), ("B4", "two"),
    ("C1", "10"), ("C2", "20"), ("C3", "30"), ("C4", "50"),
];

const CROSS: &[(&str, &str)] = &[
    ("B1", "r1"), ("B2", "r2"), ("B3", "r1"), ("B4", "r2"),
    ("C1", "c1"), ("C2", "c1"), ("C3", "c2"), ("C4", "c2"),
    ("D1", "10"), ("D2", "20"), ("D3", "30"), ("D4", "40"),
];

#[test]
fn groupby_sums_counts_and_averages() {
    for (function, expected) in [
        ("SUM", ["one|30", "two|80", "Total|110"]),
        ("COUNT", ["one|2", "two|2", "Total|4"]),
        ("AVERAGE", ["one|15", "two|40", "Total|27.5"]),
        ("LAMBDA(x,SUM(x))", ["one|30", "two|80", "Total|110"]),
    ] {
        let model = evaluated(LIST, &format!("=GROUPBY(B1:B4,C1:C4,{function})"));
        assert_eq!(grid(&model, 3, 2), expected, "{function}");
    }
}

#[test]
fn groupby_needs_the_same_number_of_rows() {
    assert_eq!(evaluated(LIST, "=GROUPBY(B1:B4,C1:C2,SUM)")._get_text("F1"), "#VALUE!");
}

#[test]
fn pivotby_crosses_rows_and_columns() {
    for (function, expected) in [
        ("SUM", ["|c1|c2", "r1|10|30", "r2|20|40"]),
        ("COUNT", ["|c1|c2", "r1|1|1", "r2|1|1"]),
    ] {
        let model = evaluated(CROSS, &format!("=PIVOTBY(B1:B4,C1:C4,D1:D4,{function},0,0,,0)"));
        assert_eq!(grid(&model, 3, 3), expected, "{function}");
    }
}

#[test]
fn whole_columns_are_read_as_far_as_used() {
    let model = evaluated(LIST, "=GROUPBY(B:B,C:C,SUM,,0,,B:B<>\"\")");
    assert_eq!(grid(&model, 3, 2), ["one|30", "two|80", "|"]);
}

#[test]
fn wrong_number_of_arguments() {
    for formula in ["=GROUPBY(B1:B4,C1:C4)", "=PIVOTBY(B1:B4,C1:C4,D1:D4)", "=GROUPBY(1,2,SUM,0,0,1,TRUE,0,0)"] {
        assert_eq!(evaluated(LIST, formula)._get_text("F1"), "#ERROR!", "{formula}");
    }
}

#[test]
fn a_function_name_is_a_function_only_where_one_is_expected() {
    let model = evaluated(LIST, "=BYROW(B1:C4,SUM)");
    assert_eq!(grid(&model, 4, 1), ["10", "20", "30", "50"]);
    assert_eq!(evaluated(LIST, "=SUM")._get_text("F1"), "#NAME?");
    // The prefix of xlsx files is read, and not shown.
    let model = evaluated(LIST, "=BYROW(B1:C4,_xleta.SUM)");
    assert_eq!(model._get_formula("F1"), "=BYROW(B1:C4,SUM)");
    assert_eq!(model._get_text("F4"), "50");
}
