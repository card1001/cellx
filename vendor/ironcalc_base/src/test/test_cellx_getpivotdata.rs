#![allow(clippy::unwrap_used)]
use std::sync::Arc;

use crate::{PivotDateGroup, PivotGroupBy, PivotLayout, PivotLine, PivotRange, PivotTableLookup};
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
            date_groups: vec![],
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
    model.pivot_tables = Arc::new(vec![poi_54436()]);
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
    assert_eq!(model._get_text("D8"), *"#REF!");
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
        date_groups: vec![],
    };
    model.pivot_tables = Arc::new(vec![PivotTableLookup { sheet: 0, row: 1, column: 1, height: 5, width: 5, layout: Arc::new(layout) }]);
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

#[test]
fn getpivotdata_finds_subtotals_and_date_items() {
    // Compact form, Region then Day on rows: a group's first line holds its subtotal.
    //   A1 Row Labels | B1 Sum of Sales
    //   A2 East       | 30   (subtotal)
    //   A3 2026-01-15 | 10
    //   A4 2026-01-16 | 20
    //   A5 West       | 5    (subtotal)
    //   A6 2026-01-15 | 5
    //   A7 Grand Total| 35
    let mut model = new_empty_model();
    for (cell, v) in [("B2", "30"), ("B3", "10"), ("B4", "20"), ("B5", "5"), ("B6", "5"), ("B7", "35")] {
        model._set(cell, v);
    }
    let layout = PivotLayout {
        data_fields: vec![vec!["Sum of Sales".into(), "Sales".into()]],
        row_fields: vec!["Region".into(), "Day".into()],
        column_fields: vec![],
        rows: vec![
            line(1, &[("Region", "East")], None),
            line(2, &[("Region", "East"), ("Day", "46037")], None),
            line(3, &[("Region", "East"), ("Day", "46038")], None),
            line(4, &[("Region", "West")], None),
            line(5, &[("Region", "West"), ("Day", "46037")], None),
            line(6, &[], None),
        ],
        columns: vec![line(1, &[], None)],
        date_groups: vec![],
    };
    model.pivot_tables = Arc::new(vec![PivotTableLookup { sheet: 0, row: 1, column: 1, height: 7, width: 2, layout: Arc::new(layout) }]);
    model._set("D1", r#"=GETPIVOTDATA("Sales",A1,"Region","East")"#);
    model._set("D2", r#"=GETPIVOTDATA("Sales",A1,"Region","East","Day",DATE(2026,1,16))"#);
    model._set("D3", r#"=GETPIVOTDATA("Sales",A1,"Day",DATE(2026,1,15),"Region","West")"#);
    model._set("D4", r#"=GETPIVOTDATA("Sales",A1,"Day",DATE(2026,1,15))"#);
    model._set("D5", r#"=GETPIVOTDATA("Sales",A1,"Region","East","Region","West")"#);
    model.evaluate();
    assert_eq!(model._get_text("D1"), *"30");
    assert_eq!(model._get_text("D2"), *"20");
    assert_eq!(model._get_text("D3"), *"5");
    // Excel shows no total of a day across regions here.
    assert_eq!(model._get_text("D4"), *"#REF!");
    assert_eq!(model._get_text("D5"), *"#REF!");
}

#[test]
fn getpivotdata_finds_date_groups_by_number_and_by_date() {
    // An Excel pivot with Date grouped by years and months (two fields):
    //   A1 Row Labels | B1 Sum of Sales
    //   A2 2024       | 30   (subtotal)
    //   A3 Jan        | 10
    //   A4 Feb        | 20
    //   A5 2025       | 7
    //   A6 Feb        | 7
    //   A7 Grand Total| 37
    let mut model = new_empty_model();
    for (cell, v) in [("B2", "30"), ("B3", "10"), ("B4", "20"), ("B5", "7"), ("B6", "7"), ("B7", "37")] {
        model._set(cell, v);
    }
    let months: Vec<String> = ["<1/1/2024", "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec", ">2/28/2025"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let layout = PivotLayout {
        data_fields: vec![vec!["Sum of Sales".into(), "Sales".into()]],
        row_fields: vec!["Years".into(), "Date".into()],
        column_fields: vec![],
        rows: vec![
            line(1, &[("Years", "2024")], None),
            line(2, &[("Years", "2024"), ("Date", "Jan")], None),
            line(3, &[("Years", "2024"), ("Date", "Feb")], None),
            line(4, &[("Years", "2025")], None),
            line(5, &[("Years", "2025"), ("Date", "Feb")], None),
            line(6, &[], None),
        ],
        columns: vec![line(1, &[], None)],
        date_groups: vec![
            PivotDateGroup { field: "Years".into(), by: PivotGroupBy::Years, items: vec!["<1/1/2024".into(), "2024".into(), "2025".into(), ">2/28/2025".into()], range: None },
            PivotDateGroup { field: "Date".into(), by: PivotGroupBy::Months, items: months, range: None },
        ],
    };
    model.pivot_tables = Arc::new(vec![PivotTableLookup { sheet: 0, row: 1, column: 1, height: 7, width: 2, layout: Arc::new(layout) }]);
    model._set("D1", r#"=GETPIVOTDATA("Sales",A1,"Years",2024,"Date",2)"#);
    model._set("D2", r#"=GETPIVOTDATA("Sales",A1,"Years",2024,"Date","Jan")"#);
    model._set("D3", r#"=GETPIVOTDATA("Sales",A1,"Years",DATE(2025,2,9),"Date",DATE(2025,2,9))"#);
    model._set("D4", r#"=GETPIVOTDATA("Sales",A1,"Years",DATE(2024,7,1))"#);
    model._set("D5", r#"=GETPIVOTDATA("Sales",A1,"Years",2024,"Date",3)"#);
    model._set("D6", r#"=GETPIVOTDATA("Sales",A1,"Years",2024,"Date",13)"#);
    model.evaluate();
    assert_eq!(model._get_text("D1"), *"20");
    assert_eq!(model._get_text("D2"), *"10");
    assert_eq!(model._get_text("D3"), *"7");
    assert_eq!(model._get_text("D4"), *"30");
    // March is not shown.
    assert_eq!(model._get_text("D5"), *"#REF!");
    // Past 12 a number is a date: 13 is 13 January 1900, so January.
    assert_eq!(model._get_text("D6"), *"10");
}

#[test]
fn getpivotdata_finds_cellx_date_groups_by_date() {
    //   A1 날짜     | B1 합계 : 매출
    //   A2 2024-Q1 | 10
    //   A3 2024-Q3 | 4
    //   A4 총합계   | 14
    let mut model = new_empty_model();
    for (cell, v) in [("B2", "10"), ("B3", "4"), ("B4", "14")] {
        model._set(cell, v);
    }
    let layout = PivotLayout {
        data_fields: vec![vec!["합계 : 매출".into(), "매출".into()]],
        row_fields: vec!["날짜".into()],
        column_fields: vec![],
        rows: vec![line(1, &[("날짜", "2024-Q1")], None), line(2, &[("날짜", "2024-Q3")], None), line(3, &[], None)],
        columns: vec![line(1, &[], None)],
        date_groups: vec![PivotDateGroup { field: "날짜".into(), by: PivotGroupBy::YearQuarters, items: vec![], range: None }],
    };
    model.pivot_tables = Arc::new(vec![PivotTableLookup { sheet: 0, row: 1, column: 1, height: 4, width: 2, layout: Arc::new(layout) }]);
    model._set("D1", r#"=GETPIVOTDATA("매출",A1,"날짜",DATE(2024,8,31))"#);
    model._set("D2", r#"=GETPIVOTDATA("매출",A1,"날짜","2024-Q1")"#);
    model._set("D3", r#"=GETPIVOTDATA("매출",A1,"날짜",DATE(2024,5,1))"#);
    model.evaluate();
    assert_eq!(model._get_text("D1"), *"4");
    assert_eq!(model._get_text("D2"), *"10");
    assert_eq!(model._get_text("D3"), *"#REF!");
}

/// An Excel pivot with one row field `field` grouped as `group`, one line per
/// `(item, value)` and a grand total.
fn grouped_model(field: &str, group: PivotDateGroup, shown: &[(&str, &str)]) -> crate::Model<'static> {
    let mut model = new_empty_model();
    let mut rows = Vec::new();
    for (i, (item, v)) in shown.iter().enumerate() {
        model._set(&format!("B{}", i + 2), v);
        rows.push(line(i as i32 + 1, &[(field, item)], None));
    }
    rows.push(line(shown.len() as i32 + 1, &[], None));
    let layout = PivotLayout {
        data_fields: vec![vec!["Sum of Sales".into(), "Sales".into()]],
        row_fields: vec![field.into()],
        column_fields: vec![],
        rows,
        columns: vec![line(1, &[], None)],
        date_groups: vec![group],
    };
    let height = shown.len() as i32 + 2;
    model.pivot_tables = Arc::new(vec![PivotTableLookup { sheet: 0, row: 1, column: 1, height, width: 2, layout: Arc::new(layout) }]);
    model
}

#[test]
fn getpivotdata_finds_number_steps_by_a_number_in_them() {
    // Price grouped from 10 to 59 in steps of 10: "<10", "10-19" … "50-59", ">59".
    let items: Vec<String> = ["<10", "10-19", "20-29", "30-39", "40-49", "50-59", ">59"].iter().map(|s| s.to_string()).collect();
    let group = PivotDateGroup {
        field: "Price".into(),
        by: PivotGroupBy::Range,
        items,
        range: Some(PivotRange { start: 10.0, end: 59.0, interval: 10.0 }),
    };
    let mut model = grouped_model("Price", group, &[("<10", "1"), ("10-19", "2"), ("30-39", "3"), (">59", "4")]);
    model._set("D1", r#"=GETPIVOTDATA("Sales",A1,"Price",15)"#);
    model._set("D2", r#"=GETPIVOTDATA("Sales",A1,"Price",30)"#);
    model._set("D3", r#"=GETPIVOTDATA("Sales",A1,"Price",39.5)"#);
    model._set("D4", r#"=GETPIVOTDATA("Sales",A1,"Price",3)"#);
    model._set("D5", r#"=GETPIVOTDATA("Sales",A1,"Price",100)"#);
    model._set("D6", r#"=GETPIVOTDATA("Sales",A1,"Price","10-19")"#);
    model._set("D7", r#"=GETPIVOTDATA("Sales",A1,"Price",25)"#);
    model.evaluate();
    assert_eq!(model._get_text("D1"), *"2");
    assert_eq!(model._get_text("D2"), *"3");
    assert_eq!(model._get_text("D3"), *"3");
    assert_eq!(model._get_text("D4"), *"1");
    assert_eq!(model._get_text("D5"), *"4");
    assert_eq!(model._get_text("D6"), *"2");
    // 20-29 is not shown.
    assert_eq!(model._get_text("D7"), *"#REF!");
}

#[test]
fn getpivotdata_finds_day_and_hour_groups() {
    // Days of the year: "<1/1/2024", "1-Jan" … "31-Dec" (366 items), ">12/31/2024".
    let mut days = vec!["<1/1/2024".to_string()];
    for k in 1..=366 {
        let d = chrono::NaiveDate::from_yo_opt(2000, k).unwrap();
        days.push(d.format("%-d-%b").to_string());
    }
    days.push(">12/31/2024".into());
    let group = PivotDateGroup { field: "Date".into(), by: PivotGroupBy::Days, items: days, range: None };
    let mut model = grouped_model("Date", group, &[("5-Jan", "1"), ("29-Feb", "2"), ("1-Mar", "3")]);
    model._set("D1", r#"=GETPIVOTDATA("Sales",A1,"Date",DATE(2024,1,5))"#);
    model._set("D2", r#"=GETPIVOTDATA("Sales",A1,"Date",DATE(2024,2,29))"#);
    // 1 March of a year without 29 February is still item "1-Mar".
    model._set("D3", r#"=GETPIVOTDATA("Sales",A1,"Date",DATE(2025,3,1)+0.75)"#);
    model._set("D4", r#"=GETPIVOTDATA("Sales",A1,"Date",DATE(2024,1,6))"#);
    model.evaluate();
    assert_eq!(model._get_text("D1"), *"1");
    assert_eq!(model._get_text("D2"), *"2");
    assert_eq!(model._get_text("D3"), *"3");
    assert_eq!(model._get_text("D4"), *"#REF!");

    // Runs of 7 days from 1 January 2024.
    let items: Vec<String> =
        ["<1/1/2024", "1/1/2024 - 1/7/2024", "1/8/2024 - 1/14/2024", ">1/14/2024"].iter().map(|s| s.to_string()).collect();
    let group = PivotDateGroup {
        field: "Date".into(),
        by: PivotGroupBy::Days,
        items,
        range: Some(PivotRange { start: 45292.0, end: 45305.0, interval: 7.0 }),
    };
    let mut model = grouped_model("Date", group, &[("1/1/2024 - 1/7/2024", "1"), ("1/8/2024 - 1/14/2024", "2")]);
    model._set("D1", r#"=GETPIVOTDATA("Sales",A1,"Date",DATE(2024,1,7))"#);
    model._set("D2", r#"=GETPIVOTDATA("Sales",A1,"Date",DATE(2024,1,8))"#);
    model.evaluate();
    assert_eq!(model._get_text("D1"), *"1");
    assert_eq!(model._get_text("D2"), *"2");

    // Hours: "<…", "12 AM" … "11 PM", ">…".
    let mut hours = vec!["<1/1/2024".to_string()];
    for h in 0..24 {
        hours.push(format!("{} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" }));
    }
    hours.push(">1/2/2024".into());
    let group = PivotDateGroup { field: "Time".into(), by: PivotGroupBy::Hours, items: hours, range: None };
    let mut model = grouped_model("Time", group, &[("12 AM", "1"), ("1 PM", "2")]);
    model._set("D1", r#"=GETPIVOTDATA("Sales",A1,"Time",13)"#);
    model._set("D2", r#"=GETPIVOTDATA("Sales",A1,"Time",TIME(13,45,0))"#);
    model._set("D3", r#"=GETPIVOTDATA("Sales",A1,"Time",DATE(2024,1,1))"#);
    model._set("D4", r#"=GETPIVOTDATA("Sales",A1,"Time",0)"#);
    model._set("D5", r#"=GETPIVOTDATA("Sales",A1,"Time","1 PM")"#);
    model._set("D6", r#"=GETPIVOTDATA("Sales",A1,"Time",14)"#);
    model.evaluate();
    assert_eq!(model._get_text("D1"), *"2");
    assert_eq!(model._get_text("D2"), *"2");
    assert_eq!(model._get_text("D3"), *"1");
    assert_eq!(model._get_text("D4"), *"1");
    assert_eq!(model._get_text("D5"), *"2");
    assert_eq!(model._get_text("D6"), *"#REF!");
}
