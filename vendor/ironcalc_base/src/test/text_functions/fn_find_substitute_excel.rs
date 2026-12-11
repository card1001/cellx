#![allow(clippy::unwrap_used)]

use crate::test::util::new_empty_model;

// Excel's saved values in IronCalc FIND_SEARCH_issue_1881.xlsx.
#[test]
fn find_empty_text_issue_1881() {
    let mut model = new_empty_model();
    model._set("A1", "abc");
    model._set("A2", "日本");
    model._set("A4", "TRUE");
    model._set("A5", "123");
    let cases = [
        ("=FIND(\"\",\"\")", "1"),
        ("=FIND(\"\",A3)", "1"),
        ("=FIND(\"\",\"abc\",4)", "4"),
        ("=FIND(\"\",A1,4)", "4"),
        ("=FIND(\"\",\"abc\",5)", "#VALUE!"),
        ("=FIND(\"\",\"abc\",3)", "3"),
        ("=FIND(\"\",\"abc\")", "1"),
        ("=FIND(\"\",TRUE,5)", "5"),
        ("=FIND(\"\",A4,5)", "5"),
        ("=FIND(\"\",A5,4)", "4"),
        ("=FIND(\"\",\"日本\",3)", "3"),
        ("=FIND(\"\",A2,3)", "3"),
        ("=FIND(\"\",\"日本\",4)", "#VALUE!"),
        ("=FIND(\"本\",\"日本\",2)", "2"),
        ("=FIND(\"本\",\"日本\",3)", "#VALUE!"),
        ("=FIND(\"c\",\"abc\",4)", "#VALUE!"),
        ("=SEARCH(\"\",\"\")", "#VALUE!"),
        ("=SEARCH(\"\",\"abc\",4)", "#VALUE!"),
        ("=SEARCH(\"\",\"abc\",3)", "3"),
        ("=SEARCH(\"\",A3)", "#VALUE!"),
        ("=FIND(\"\",\"abc\",0)", "#VALUE!"),
    ];
    for (i, (formula, _)) in cases.iter().enumerate() {
        model._set(&format!("B{}", i + 1), formula);
    }
    model.evaluate();
    for (i, (formula, expected)) in cases.iter().enumerate() {
        assert_eq!(model._get_text(&format!("B{}", i + 1)), *expected, "{formula}");
    }
}

// Excel's saved values in IronCalc SUBSTITUTE_issue_1889.xlsx.
#[test]
fn substitute_logical_instance_issue_1889() {
    let mut model = new_empty_model();
    model._set("A1", "a-b-c");
    model._set("A2", "TRUE");
    model._set("A3", "FALSE");
    model._set("A5", "'1");
    let cases = [
        ("=SUBSTITUTE(\"a-b-c\",\"-\",\"+\",TRUE)", "#VALUE!"),
        ("=SUBSTITUTE(\"a-b-c\",\"-\",\"+\",FALSE)", "#VALUE!"),
        ("=SUBSTITUTE(A1,\"-\",\"+\",A2)", "#VALUE!"),
        ("=SUBSTITUTE(A1,\"-\",\"+\",A3)", "#VALUE!"),
        ("=SUBSTITUTE(A1,\"-\",\"+\",A4)", "#VALUE!"),
        ("=SUBSTITUTE(A1,\"-\",\"+\",A5)", "a+b-c"),
        ("=SUBSTITUTE(A1,\"-\",\"+\",2)", "a-b+c"),
        ("=SUBSTITUTE(A1,\"-\",\"+\",1.9)", "a+b-c"),
        ("=SUBSTITUTE(A1,\"-\",\"+\",\"TRUE\")", "#VALUE!"),
        ("=SUBSTITUTE(\"a-b-c\",\"\",\"+\",TRUE)", "#VALUE!"),
        ("=SUBSTITUTE(\"a-b-c\",\"\",\"+\",1)", "a-b-c"),
        ("=SUBSTITUTE(A1,\"-\",\"+\")", "a+b+c"),
    ];
    for (i, (formula, _)) in cases.iter().enumerate() {
        model._set(&format!("B{}", i + 1), formula);
    }
    model.evaluate();
    for (i, (formula, expected)) in cases.iter().enumerate() {
        assert_eq!(model._get_text(&format!("B{}", i + 1)), *expected, "{formula}");
    }
}
