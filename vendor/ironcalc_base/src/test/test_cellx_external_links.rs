#![allow(clippy::unwrap_used)]
use std::collections::HashMap;
use std::sync::Arc;

use crate::expressions::token::Error;
use crate::test::util::new_empty_model;
use crate::{ExternalBook, ExternalSheet, ExternalValue};

// The links of Apache POI's ref2-56737.xlsx: two links to 56737.xls with
// Uses!A1 "Hello!", Defines!A1 "Test A1", Defines!B2 142, and a sheet whose
// values could not be read (refreshError).
fn books() -> Arc<Vec<ExternalBook>> {
    let uses: HashMap<_, _> = [((1, 1), ExternalValue::String("Hello!".into())), ((1, 3), ExternalValue::Number(5.0))].into();
    let defines: HashMap<_, _> = [
        ((1, 1), ExternalValue::String("Test A1".into())),
        ((2, 2), ExternalValue::Number(142.0)),
        ((3, 2), ExternalValue::Boolean(true)),
        ((4, 2), ExternalValue::Error(Error::DIV)),
    ]
    .into();
    Arc::new(vec![
        ExternalBook {
            target: "56737.xlsx".into(),
            sheets: vec![
                ExternalSheet { name: "Uses".into(), cells: Some(uses) },
                ExternalSheet { name: "My Defines".into(), cells: Some(defines) },
                ExternalSheet { name: "56737".into(), cells: None },
            ],
        },
        ExternalBook { target: "file:///C:\\data\\Other Book.xlsx".into(), sheets: vec![ExternalSheet { name: "Sheet0".into(), cells: Some([((1, 1), ExternalValue::Number(7.0)), ((1, 2), ExternalValue::Number(8.0))].into()) }] },
    ])
}

#[test]
fn references_to_other_workbooks_read_the_saved_values() {
    let mut model = new_empty_model();
    model.external_books = books();
    model._set("A1", "=[1]Uses!$A$1");
    model._set("A2", "='[1]My Defines'!B2+1");
    model._set("A3", "=[1]'My Defines'!B3");
    model._set("A4", "='[1]My Defines'!B4");
    model._set("A5", "=SUM('[1]My Defines'!A1:B3)");
    model._set("A6", "=SUM('[Other Book.xlsx]Sheet0'!A1:B1)");
    model._set("A7", "=[1]uses!A1");
    // Not in the cache: empty. A sheet without values, a book or sheet that is not there: #REF!.
    model._set("A8", "=[1]Uses!Z9");
    model._set("A9", "=COUNTA([1]Uses!A1:Z9)");
    model._set("B1", "=[2]Sheet1!A1");
    model._set("B2", "=[1]56737!A1");
    model._set("B3", "=[3]Uses!A1");
    model._set("B4", "=[1]Nope!A1");
    model._set("B5", "=SUM([1]56737!A1:B2)");
    model._set("B6", "=Sheet9!A1");
    model.evaluate();
    assert_eq!(model._get_text("A1"), "Hello!");
    assert_eq!(model._get_text("A2"), "143");
    assert_eq!(model._get_text("A3"), "TRUE");
    assert_eq!(model._get_text("A4"), "#DIV/0!");
    assert_eq!(model._get_text("A5"), "142");
    assert_eq!(model._get_text("A6"), "15");
    assert_eq!(model._get_text("A7"), "Hello!");
    assert_eq!(model._get_text("A8"), "0");
    assert_eq!(model._get_text("A9"), "2");
    for cell in ["B1", "B2", "B3", "B4", "B5", "B6"] {
        assert_eq!(model._get_text(cell), "#REF!", "{cell}");
    }
    // The formula is kept as written.
    assert_eq!(model._get_formula("A1"), "=[1]Uses!$A$1");
}

#[test]
fn without_links_other_workbooks_are_ref_errors() {
    let mut model = new_empty_model();
    model._set("A1", "=[1]Uses!$A$1");
    model.evaluate();
    assert_eq!(model._get_text("A1"), "#REF!");
}
