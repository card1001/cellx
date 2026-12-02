#![allow(clippy::unwrap_used)]

use crate::test::util::new_empty_model;

// Apache POI's 46535.xlsx: a name with backslashes after its first character
// reads as a name; undefined, it is #NAME? (Excel's saved value).
#[test]
fn backslash_in_name() {
    let mut model = new_empty_model();
    model.new_defined_name("Rate\\1", None, "21").unwrap();
    model._set("A1", "=HSI\\10_1\\1460_1___val");
    model._set("A2", "=Rate\\1*2");
    model._set("A3", "=IF(HSI\\10_1\\1460_1\\1470_1___val<>\"\",HSI\\10_1\\1460_1\\1470_1___val,\"\")");
    model.evaluate();
    assert_eq!(model._get_text("A1"), "#NAME?");
    assert_eq!(model._get_text("A2"), "42");
    assert_eq!(model._get_text("A3"), "#NAME?");
    assert_eq!(model._get_formula("A1"), "=HSI\\10_1\\1460_1___val");
}
