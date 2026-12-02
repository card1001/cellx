#![allow(clippy::unwrap_used)]

use crate::test::util::new_empty_model;

#[test]
fn test_vlookup_range_sorted() {
    let mut model = new_empty_model();
    // First column is the (sorted) search column, second column holds the results.
    model._set("A1", "10");
    model._set("A2", "20");
    model._set("A3", "30");
    model._set("B1", "a");
    model._set("B2", "b");
    model._set("B3", "c");
    model._set("D1", "=VLOOKUP(20,A1:B3,2)");
    model.evaluate();
    assert_eq!(model._get_text("D1"), "b");
}

#[test]
fn test_vlookup_range_exact() {
    let mut model = new_empty_model();
    model._set("A1", "banana");
    model._set("A2", "apple");
    model._set("A3", "cherry");
    model._set("B1", "1");
    model._set("B2", "2");
    model._set("B3", "3");
    model._set("D1", r#"=VLOOKUP("apple",A1:B3,2,FALSE)"#);
    model.evaluate();
    assert_eq!(model._get_text("D1"), "2");
}

#[test]
fn test_vlookup_array_sorted() {
    let mut model = new_empty_model();
    model._set("A1", "=VLOOKUP(20,{10,\"a\";20,\"b\";30,\"c\"},2)");
    model.evaluate();
    assert_eq!(model._get_text("A1"), "b");
}

#[test]
fn test_vlookup_array_exact() {
    let mut model = new_empty_model();
    model._set(
        "A1",
        r#"=VLOOKUP("banana",{"apple",1;"banana",2;"cherry",3},2,FALSE)"#,
    );
    model.evaluate();
    assert_eq!(model._get_text("A1"), "2");
}

#[test]
fn test_vlookup_array_wildcard() {
    let mut model = new_empty_model();
    model._set(
        "A1",
        r#"=VLOOKUP("ban*",{"apple",1;"banana",2;"cherry",3},2,FALSE)"#,
    );
    model.evaluate();
    assert_eq!(model._get_text("A1"), "2");
}

#[test]
fn test_vlookup_array_not_found() {
    let mut model = new_empty_model();
    model._set("A1", "=VLOOKUP(99,{10,\"a\";20,\"b\";30,\"c\"},2,FALSE)");
    model.evaluate();
    assert_eq!(model._get_text("A1"), "#N/A");
}

#[test]
fn test_vlookup_array_column_index_out_of_range() {
    let mut model = new_empty_model();
    model._set("A1", "=VLOOKUP(20,{10,\"a\";20,\"b\";30,\"c\"},3)");
    model.evaluate();
    assert_eq!(model._get_text("A1"), "#REF!");
}

#[test]
fn test_vlookup_array_sorted_largest_smaller() {
    let mut model = new_empty_model();
    // 25 is not present, sorted search returns the largest value <= 25, i.e. 20.
    model._set("A1", "=VLOOKUP(25,{10,\"a\";20,\"b\";30,\"c\"},2)");
    model.evaluate();
    assert_eq!(model._get_text("A1"), "b");
}

// IronCalc HLOOKUP_VLOOKUP_issue_1762.xlsx (Excel values): an index below 1
// is #VALUE!, past the table #REF!, fractions are truncated.
#[test]
fn test_hlookup_vlookup_index_out_of_table() {
    let mut model = new_empty_model();
    model._set("A1", "1");
    model._set("B1", "one");
    model._set("C1", "10");
    model._set("A2", "2");
    model._set("B2", "two");
    model._set("C2", "20");
    let cases = [
        ("HLOOKUP(1,$A$1:$C$2,0,FALSE)", "#VALUE!"),
        ("HLOOKUP(1,$A$1:$C$2,-1,FALSE)", "#VALUE!"),
        ("HLOOKUP(1,$A$1:$C$2,0.5,FALSE)", "#VALUE!"),
        ("HLOOKUP(1,$A$1:$C$2,3,FALSE)", "#REF!"),
        ("HLOOKUP(1,$A$1:$C$2,1.9,FALSE)", "1"),
        ("HLOOKUP(\"one\",$A$1:$C$2,2.5,FALSE)", "two"),
        ("VLOOKUP(2,$A$1:$C$2,0,FALSE)", "#VALUE!"),
        ("VLOOKUP(2,$A$1:$C$2,-1,FALSE)", "#VALUE!"),
        ("VLOOKUP(2,$A$1:$C$2,0.5,FALSE)", "#VALUE!"),
        ("VLOOKUP(2,$A$1:$C$2,4,FALSE)", "#REF!"),
        ("VLOOKUP(2,$A$1:$C$2,2.5,FALSE)", "two"),
        ("VLOOKUP(2,$A$1:$C$2,TRUE,FALSE)", "2"),
    ];
    for (i, (formula, _)) in cases.iter().enumerate() {
        model._set(&format!("E{}", i + 1), &format!("={formula}"));
    }
    model.evaluate();
    for (i, (formula, expected)) in cases.iter().enumerate() {
        assert_eq!(model._get_text(&format!("E{}", i + 1)), *expected, "{formula}");
    }
}
