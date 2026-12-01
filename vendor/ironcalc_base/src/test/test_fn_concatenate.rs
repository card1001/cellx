#![allow(clippy::unwrap_used)]

use crate::test::util::new_empty_model;

#[test]
fn fn_concatenate_args_number() {
    let mut model = new_empty_model();
    model._set("A1", "=CONCATENATE()");

    model.evaluate();

    assert_eq!(model._get_text("A1"), *"#ERROR!");
}

#[test]
fn fn_concatenate() {
    let mut model = new_empty_model();
    model._set("A1", "Hello");
    model._set("A2", " my ");
    model._set("A3", "World");

    model._set("B1", r#"=CONCATENATE(A1, A2, A3, "!")"#);
    model._set("C2", r#"=CONCATENATE(@A1:A3, "!")"#);
    // A range argument spills one result per cell (Excel 365).
    model._set("B2", r#"=CONCATENATE(A1:A3, "!")"#);
    model._set("D3", r#"=CONCAT(A1:A3, "!")"#);

    model.evaluate();

    assert_eq!(model._get_text("B1"), *"Hello my World!");
    assert_eq!(model._get_text("B2"), *"Hello!");
    assert_eq!(model._get_text("B3"), *" my !");
    assert_eq!(model._get_text("B4"), *"World!");
    assert_eq!(model._get_text("D3"), *"Hello my World!");
    assert_eq!(model._get_text("C2"), *" my !");
}

#[test]
fn fn_concatenate_arrays_broadcast() {
    let mut model = new_empty_model();
    model._set("A1", "a");
    model._set("A2", "b");
    model._set("B1", "1");
    model._set("B2", "TRUE");
    // Column against row broadcasts to a 2x2 block.
    model._set("D1", r#"=CONCATENATE(A1:A2, {"x","y"})"#);
    // Element-wise over two ranges, numbers and booleans as text.
    model._set("D4", "=CONCATENATE(A1:A2, B1:B2)");
    // An error element stays in its own place.
    model._set("D7", r#"=CONCATENATE({"p",#N/A}, "q")"#);
    // Consumed in an array context.
    model._set("G1", r#"=COUNTA(CONCATENATE(A1:A2, "!"))"#);
    // A scalar error is the result as before.
    model._set("G2", r#"=CONCATENATE("a", 1/0)"#);
    model.evaluate();
    assert_eq!(model._get_text("D1"), *"ax");
    assert_eq!(model._get_text("E1"), *"ay");
    assert_eq!(model._get_text("D2"), *"bx");
    assert_eq!(model._get_text("E2"), *"by");
    assert_eq!(model._get_text("D4"), *"a1");
    assert_eq!(model._get_text("D5"), *"bTRUE");
    assert_eq!(model._get_text("D7"), *"pq");
    assert_eq!(model._get_text("E7"), *"#N/A");
    assert_eq!(model._get_text("G1"), *"2");
    assert_eq!(model._get_text("G2"), *"#DIV/0!");
}
