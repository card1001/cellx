//! 피벗 소계: which groups of a pivot's rows have a subtotal, and the lines
//! they add to its output. The values come from the source rows like every
//! other cell's (`Workbook::pivot_query`, `Workbook::evaluate_program`).

use std::cmp::Ordering;
use std::collections::HashSet;

use crate::extras::{PivotDef, ShowAs};
use crate::objects::{compare_keys, key_text};
use crate::value::Scalar;

/// What a subtotal's label adds to its item, as Excel does in Korean.
const SUFFIX: &str = " 요약";

impl PivotDef {
    /// The subtotal of the row field at `depth`: whether it is above its group.
    /// The last row field has no group to total.
    pub fn subtotal_at(&self, depth: usize) -> Option<bool> {
        let field = self.rows.get(depth).filter(|_| depth + 1 < self.rows.len())?;
        self.subtotals.iter().find(|s| s.field.eq_ignore_ascii_case(field)).map(|s| s.top)
    }

    pub fn has_subtotals(&self) -> bool {
        (0..self.rows.len()).any(|d| self.subtotal_at(d).is_some())
    }

    /// Leaves out the settings of fields that are not on the rows, and repeats.
    pub(crate) fn tidy_subtotals(&mut self) {
        let mut seen: Vec<String> = Vec::new();
        let rows = &self.rows;
        self.subtotals.retain(|s| {
            let name = s.field.to_lowercase();
            let keep = !seen.contains(&name) && rows.iter().any(|r| r.eq_ignore_ascii_case(&s.field));
            seen.push(name);
            keep
        });
    }

    /// The groups whose values the pivot needs besides its rows and totals, as
    /// the number of leading row fields they are of: those with a subtotal, or
    /// all of them when groups are sorted by value or a value is a percentage
    /// of its parent.
    pub(crate) fn group_prefixes(&self) -> Vec<usize> {
        let nr = self.rows.len();
        let all = self.values.iter().any(|v| v.show_as == Some(ShowAs::PercentOfParentRow))
            || (self.sort.is_some() && (self.has_subtotals() || self.has_collapsed()));
        let collapsed = self.collapsed_sets();
        // A collapsed group shows its own values, with or without subtotals.
        (1..nr).filter(|n| all || self.subtotal_at(n - 1).is_some() || !collapsed[n - 1].is_empty()).collect()
    }

    /// Which row field's group a line with these labels is the subtotal of.
    /// Only the last label of a subtotal has the suffix and nothing follows it
    /// (an item without a value has the label "(비어 있음)").
    pub(crate) fn subtotal_depth(&self, labels: &[String]) -> Option<usize> {
        let last = labels.iter().rposition(|l| !l.is_empty())?;
        (self.subtotal_at(last).is_some() && labels[last].ends_with(SUFFIX)).then_some(last)
    }
}

/// The item a subtotal's label is of.
pub(crate) fn subtotal_item(label: &str) -> &str {
    label.strip_suffix(SUFFIX).unwrap_or(label)
}

/// A row of the output: an item of every row field, or a group's subtotal.
pub(crate) struct Line<'a> {
    /// The items of the row fields, up to the group's for a subtotal.
    pub key: &'a [Scalar],
    pub subtotal: bool,
}

impl Line<'_> {
    /// The cells of the `nr` label columns.
    pub fn labels(&self, nr: usize) -> Vec<Scalar> {
        let mut out: Vec<Scalar> = self.key.iter().map(|k| if matches!(k, Scalar::Empty) { Scalar::Text(key_text(k)) } else { k.clone() }).collect();
        if self.subtotal {
            if let Some(last) = out.last_mut() {
                *last = Scalar::Text(format!("{}{SUFFIX}", key_text(last)));
            }
        }
        out.resize(nr, Scalar::Empty);
        out
    }
}

/// The rows of the output with the subtotals above or below their groups. The
/// rows of a group follow each other ([`sort_groups`]).
pub(crate) fn lines<'a>(def: &PivotDef, row_keys: &'a [Vec<Scalar>]) -> Vec<Line<'a>> {
    let depths: Vec<(usize, bool)> = (0..def.rows.len()).filter_map(|d| def.subtotal_at(d).map(|top| (d, top))).collect();
    // A collapsed group's rows are one, with the items up to its own.
    let collapsed = def.collapsed_sets();
    let mut seen = HashSet::new();
    let keys: Vec<&[Scalar]> = row_keys
        .iter()
        .filter_map(|k| match (0..collapsed.len().min(k.len())).find(|&d| collapsed[d].contains(key_text(&k[d]).as_str())) {
            Some(d) => seen.insert(k[..=d].iter().map(key_text).collect::<Vec<_>>()).then_some(&k[..=d]),
            None => Some(&k[..]),
        })
        .collect();
    let mut out = Vec::with_capacity(keys.len());
    // The first field in which two neighbours differ; its group and those inside end there.
    let edge = |a: &[Scalar], b: Option<&&[Scalar]>| match b {
        Some(b) if !depths.is_empty() => a.iter().zip(b.iter()).position(|(x, y)| key_text(x) != key_text(y)).unwrap_or(a.len().min(b.len())),
        _ => 0,
    };
    let mut start = 0;
    for (i, key) in keys.iter().copied().enumerate() {
        // A group collapsed at a field has no subtotal of its own there or inside.
        for (d, _) in depths.iter().filter(|(d, top)| *top && *d >= start && *d + 1 < key.len()) {
            out.push(Line { key: &key[..=*d], subtotal: true });
        }
        out.push(Line { key, subtotal: false });
        let end = edge(key, keys.get(i + 1));
        for (d, _) in depths.iter().rev().filter(|(d, top)| !*top && *d >= end && *d + 1 < key.len()) {
            out.push(Line { key: &key[..=*d], subtotal: true });
        }
        start = end;
    }
    out
}

/// Sorts rows group by group: the outermost field's groups by `value` (smallest
/// first) or, without one, by their items; then the groups within each. Rows of
/// one group always end up together.
pub(crate) fn sort_groups(row_keys: &mut Vec<Vec<Scalar>>, value: impl Fn(&[Scalar]) -> Option<f64>) {
    let mut rows: Vec<(Vec<(Option<f64>, String)>, Vec<Scalar>)> = std::mem::take(row_keys)
        .into_iter()
        .map(|k| ((0..k.len()).map(|d| (value(&k[..=d]), key_text(&k[d]))).collect(), k))
        .collect();
    rows.sort_by(|(a, x), (b, y)| {
        for d in 0..x.len().min(y.len()) {
            if a[d].1 == b[d].1 {
                continue;
            }
            let by_value = match (a[d].0, b[d].0) {
                (Some(m), Some(n)) => m.total_cmp(&n),
                _ => Ordering::Equal,
            };
            // Items that differ only in case keep their own groups.
            return by_value.then_with(|| compare_keys(&x[d], &y[d])).then_with(|| a[d].1.cmp(&b[d].1));
        }
        Ordering::Equal
    });
    *row_keys = rows.into_iter().map(|(_, k)| k).collect();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calcfield::PivotCalcField;
    use crate::extras::{Aggregate, DateGroup, PivotDateGroup, PivotSort, PivotSource, PivotSubtotal, PivotValue};
    use crate::objects::tests::{model_book, model_pivot};
    use crate::workbook::Workbook;

    const DATA: [[&str; 5]; 7] = [
        ["지역", "상품", "월", "금액", "수량"],
        ["서울", "A", "1", "10", "1"],
        ["서울", "A", "2", "20", "1"],
        ["서울", "B", "1", "60", "4"],
        ["부산", "A", "1", "30", "3"],
        ["부산", "B", "2", "50", "1"],
        ["부산", "B", "2", "30", "0"],
    ];

    fn book() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        let cells: Vec<_> = DATA.iter().enumerate()
            .flat_map(|(i, r)| r.iter().enumerate().map(move |(j, v)| (i as i32 + 1, j as i32 + 1, v.to_string())))
            .collect();
        wb.set_inputs(0, &cells).unwrap();
        wb
    }

    fn sub(field: &str, top: bool) -> PivotSubtotal {
        PivotSubtotal { field: field.into(), top }
    }

    fn value(field: &str, agg: Aggregate, show_as: Option<ShowAs>) -> PivotValue {
        PivotValue { field: field.into(), agg, measure: None, show_as }
    }

    fn pivot(rows: &[&str], columns: Option<&str>, values: Vec<PivotValue>, subtotals: Vec<PivotSubtotal>) -> PivotDef {
        let source = PivotSource::Range { range: "Sheet1!A1:E7".into() };
        PivotDef { source, values, subtotals, ..model_pivot(rows, columns, &[], 10) }
    }

    fn shown(wb: &Workbook, p: &PivotDef) -> Vec<String> {
        (0..p.extent.0)
            .map(|r| (0..p.extent.1).map(|c| wb.model().get_formatted_cell_value(p.sheet, p.row + r, p.col + c).unwrap()).collect::<Vec<_>>().join("|"))
            .collect()
    }

    fn save(wb: &mut Workbook, def: PivotDef) -> (PivotDef, Vec<String>) {
        let p = wb.save_pivot(def, false).unwrap();
        let text = shown(wb, &p);
        (p, text)
    }

    #[test]
    fn subtotals_come_from_the_source_rows_below_or_above_their_groups() {
        let mut wb = book();
        let values = || vec![value("금액", Aggregate::Sum, None), value("금액", Aggregate::Average, None), value("금액", Aggregate::Count, None), value("금액", Aggregate::Max, None)];
        let (p, plain) = save(&mut wb, pivot(&["지역", "상품"], None, values(), vec![]));
        assert_eq!(plain[1..], ["부산|A|30.00|30.00|1.00|30.00", "부산|B|80.00|40.00|2.00|50.00", "서울|A|30.00|15.00|2.00|20.00", "서울|B|60.00|60.00|1.00|60.00", "총합계||200.00|33.33|6.00|60.00"]);
        // An average of the rows (110 / 3), not of the averages shown (35).
        let below = PivotDef { id: p.id, ..pivot(&["지역", "상품"], None, values(), vec![sub("지역", false)]) };
        let (p, text) = save(&mut wb, below);
        assert_eq!(text[1..], [
            "부산|A|30.00|30.00|1.00|30.00", "부산|B|80.00|40.00|2.00|50.00", "부산 요약||110.00|36.67|3.00|50.00",
            "서울|A|30.00|15.00|2.00|20.00", "서울|B|60.00|60.00|1.00|60.00", "서울 요약||90.00|30.00|3.00|60.00",
            "총합계||200.00|33.33|6.00|60.00",
        ]);
        let bold = |wb: &Workbook, r: i32| wb.model().get_style_for_cell(0, r, 12).unwrap().font.b;
        assert_eq!((3..=5).map(|r| bold(&wb, r)).collect::<Vec<_>>(), [false, true, false]);
        let above = PivotDef { id: p.id, ..pivot(&["지역", "상품"], None, values(), vec![sub("지역", true)]) };
        let (p, text) = save(&mut wb, above);
        assert_eq!(text[1..4], ["부산 요약||110.00|36.67|3.00|50.00", "부산|A|30.00|30.00|1.00|30.00", "부산|B|80.00|40.00|2.00|50.00"]);
        // Undo puts the table without them back, and none are left behind.
        wb.undo().unwrap();
        assert_eq!(wb.pivots()[0].subtotals, [sub("지역", false)]);
        let (_, text) = save(&mut wb, PivotDef { id: p.id, ..pivot(&["지역", "상품"], None, values(), vec![]) });
        assert_eq!(text, plain);
        assert_eq!(wb.value(0, 7, 10).unwrap(), Scalar::Empty);
    }

    #[test]
    fn every_outer_field_can_have_its_own_subtotals() {
        let mut wb = book();
        let sum = || vec![value("금액", Aggregate::Sum, None)];
        let (p, text) = save(&mut wb, pivot(&["지역", "상품", "월"], None, sum(), vec![sub("지역", false), sub("상품", true)]));
        assert_eq!(text[1..], [
            "부산|A 요약||30", "부산|A|1|30", "부산|B 요약||80", "부산|B|2|80", "부산 요약|||110",
            "서울|A 요약||30", "서울|A|1|10", "서울|A|2|20", "서울|B 요약||60", "서울|B|1|60", "서울 요약|||90", "총합계|||200",
        ]);
        // The last field has none, nor has a field that left the rows.
        let (p, text) = save(&mut wb, PivotDef { id: p.id, ..pivot(&["상품", "지역"], None, sum(), vec![sub("지역", false), sub("월", false)]) });
        assert_eq!(text.len(), 6);
        assert_eq!(p.subtotals, [sub("지역", false)]);
        // With a column field every column has its own.
        let (_, text) = save(&mut wb, PivotDef { id: p.id, ..pivot(&["지역", "상품"], Some("월"), sum(), vec![sub("지역", false)]) });
        assert_eq!(text[1..], ["지역|상품|1|2|총합계", "부산|A|30||30", "부산|B||80|80", "부산 요약||30|80|110", "서울|A|10|20|30", "서울|B|60||60", "서울 요약||70|20|90", "총합계||100|100|200"]);
        let find = r#"=GETPIVOTDATA("금액",J1,"지역","서울","월",1)"#;
        wb.set_inputs(0, &[(30, 1, find.into()), (31, 1, r#"=GETPIVOTDATA("금액",J1,"지역","부산")"#.into())]).unwrap();
        assert_eq!((wb.value(0, 30, 1).unwrap(), wb.value(0, 31, 1).unwrap()), (Scalar::Number(70.0), Scalar::Number(110.0)));
    }

    #[test]
    fn groups_stay_together_when_sorted_by_value() {
        let mut wb = book();
        let sorted = |subtotals| PivotDef { sort: Some(PivotSort { value: 0, descending: true }), ..pivot(&["지역", "상품"], None, vec![value("금액", Aggregate::Sum, None)], subtotals) };
        let (p, text) = save(&mut wb, sorted(vec![]));
        assert_eq!(text[1..], ["부산|B|80", "서울|B|60", "부산|A|30", "서울|A|30", "총합계||200"]);
        let (_, text) = save(&mut wb, PivotDef { id: p.id, ..sorted(vec![sub("지역", false)]) });
        assert_eq!(text[1..], ["부산|B|80", "부산|A|30", "부산 요약||110", "서울|B|60", "서울|A|30", "서울 요약||90", "총합계||200"]);
        // Items that differ in case are groups of their own.
        let mut keys: Vec<Vec<Scalar>> = [("a", "1"), ("A", "1"), ("a", "2")].iter().map(|(x, y)| vec![Scalar::Text(x.to_string()), Scalar::Text(y.to_string())]).collect();
        sort_groups(&mut keys, |_| None);
        assert_eq!(keys.iter().map(|k| key_text(&k[0])).collect::<Vec<_>>(), ["A", "a", "a"]);
    }

    #[test]
    fn calculated_fields_and_show_values_as_work_on_subtotals() {
        let mut wb = book();
        let calculated = vec![PivotCalcField { name: "단가".into(), formula: "금액/수량".into() }];
        let def = PivotDef { calculated, ..pivot(&["지역", "상품"], None, vec![value("단가", Aggregate::Sum, None)], vec![sub("지역", false)]) };
        let (p, text) = save(&mut wb, def);
        // 부산: 110 / 4 of the group's sums, not 10 + 80.
        assert_eq!(text[1..], ["부산|A|10.00", "부산|B|80.00", "부산 요약||27.50", "서울|A|15.00", "서울|B|15.00", "서울 요약||15.00", "총합계||20.00"]);

        let mut show = |s: ShowAs, column: Option<&str>, subtotals: Vec<PivotSubtotal>| {
            save(&mut wb, PivotDef { id: p.id, ..pivot(&["지역", "상품"], column, vec![value("금액", Aggregate::Sum, Some(s))], subtotals) }).1
        };
        let below = || vec![sub("지역", false)];
        assert_eq!(show(ShowAs::PercentOfTotal, None, below())[1..4], ["부산|A|15.00%", "부산|B|40.00%", "부산 요약||55.00%"]);
        // Of the group's total; the group's own of the grand total.
        let parent = show(ShowAs::PercentOfParentRow, None, below());
        assert_eq!(parent[1..], ["부산|A|27.27%", "부산|B|72.73%", "부산 요약||55.00%", "서울|A|33.33%", "서울|B|66.67%", "서울 요약||45.00%", "총합계||100.00%"]);
        // The same percentages when the subtotals are not shown.
        let hidden = show(ShowAs::PercentOfParentRow, None, vec![]);
        assert_eq!(hidden[1..], ["부산|A|27.27%", "부산|B|72.73%", "서울|A|33.33%", "서울|B|66.67%", "총합계||100.00%"]);
        let parent = show(ShowAs::PercentOfParentRow, Some("월"), below());
        assert_eq!(parent[2..5], ["부산|A|100.00%|0.00%|27.27%", "부산|B|0.00%|100.00%|72.73%", "부산 요약||30.00%|80.00%|55.00%"]);
        assert_eq!(parent[8], "총합계||100.00%|100.00%|100.00%");
        let parent = show(ShowAs::PercentOfParentColumn, Some("월"), below());
        assert_eq!(parent[4..6], ["부산 요약||27.27%|72.73%|100.00%", "서울|A|33.33%|66.67%|100.00%"]);
        assert_eq!(parent[8], "총합계||50.00%|50.00%|100.00%");
        // A running total within the group has none; over the groups they run too.
        let run = |f: &str| ShowAs::RunningTotal { field: f.into() };
        assert_eq!(show(run("상품"), None, below())[1..], ["부산|A|30", "부산|B|110", "부산 요약||", "서울|A|30", "서울|B|90", "서울 요약||", "총합계||"]);
        assert_eq!(show(run("지역"), None, below())[1..], ["부산|A|30", "부산|B|80", "부산 요약||110", "서울|A|60", "서울|B|140", "서울 요약||200", "총합계||"]);
        assert_eq!(show(run("월"), Some("월"), below())[4], "부산 요약||30|110|");
    }

    #[test]
    fn data_sheets_the_data_model_and_measures_have_subtotals() {
        let mut wb = model_book();
        let mut table = model_pivot(&["pid", "cid"], None, &[("amount", Aggregate::Average)], 1);
        table.source = PivotSource::Table { name: "sales".into() };
        table.subtotals = vec![sub("pid", false)];
        let (_, text) = save(&mut wb, table);
        assert_eq!(text[1..], ["p1|10|5.00", "p1|11|1.00", "p1|99|2.00", "p1 요약||2.67", "p2|10|7.00", "p2|(비어 있음)|4.00", "p2 요약||5.50", "총합계||3.80"]);

        // Distinct customers: 10 buys both products.
        let values = [("sales[amount]", Aggregate::Sum), ("sales[cid]", Aggregate::CountDistinct)];
        let mut model = model_pivot(&["customers[region]", "products[category]"], None, &values, 10);
        model.subtotals = vec![sub("CUSTOMERS[region]", false)];
        let (p, text) = save(&mut wb, model.clone());
        assert_eq!(p.subtotals, [sub("customers[region]", false)]);
        let expected = ["부산|A|1|1", "부산 요약||1|1", "서울|A|5|1", "서울|B|7|1", "서울 요약||12|1", "(비어 있음)|A|2|1", "(비어 있음)|B|4|1", "(비어 있음) 요약||6|2", "총합계||19|4"];
        assert_eq!(text[1..], expected);
        // The same through measures, which are worked out per group.
        wb.save_measure(None, crate::model::Measure { name: "고객 수".into(), table: "sales".into(), expression: "DISTINCTCOUNT(sales[cid])".into(), decimals: None }).unwrap();
        model.values[1] = PivotValue { field: String::new(), agg: Aggregate::Sum, measure: Some("고객 수".into()), show_as: None };
        model.col = 20;
        let (_, text) = save(&mut wb, model.clone());
        assert_eq!(text[1..], expected);
        model.columns = Some("sales[pid]".into());
        model.values.remove(0);
        model.col = 30;
        let (_, text) = save(&mut wb, model);
        assert!(text.contains(&"(비어 있음) 요약||1|1|2".to_string()), "{text:?}");
    }

    fn table_xml(path: &std::path::Path) -> String {
        let mut z = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let mut s = String::new();
        std::io::Read::read_to_string(&mut z.by_name("xl/pivotTables/pivotTable1.xml").unwrap(), &mut s).unwrap();
        roxmltree::Document::parse(&s).unwrap();
        s
    }

    #[test]
    fn subtotals_are_written_and_read_back() {
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("subtotals.xlsx");
        for (subtotals, parts) in [
            (vec![], vec![r#"<pivotField axis="axisRow" defaultSubtotal="0" showAll="0"><items count="2"><item x="0"/><item x="1"/></items>"#, r#"<rowFields count="3"><field x="0"/><field x="1"/><field x="2"/></rowFields><colFields"#]),
            (
                vec![sub("지역", false), sub("상품", false)],
                vec![
                    r#"<pivotField axis="axisRow" compact="0" outline="0" defaultSubtotal="1" subtotalTop="0" showAll="0"><items count="3"><item x="0"/><item x="1"/><item t="default"/></items>"#,
                    // 부산 A 1, A 요약, B 2, B 요약, 부산 요약, 서울 A 1, 2, ...
                    r#"<rowItems count="12"><i><x/><x/><x/></i><i t="default" r="1"><x/></i><i r="1"><x v="1"/><x v="1"/></i><i t="default" r="1"><x v="1"/></i><i t="default"><x/></i><i><x v="1"/><x/><x/></i><i r="2"><x v="1"/></i>"#,
                    r#"<i t="grand"><x/></i></rowItems>"#,
                    r#"<colItems count="2"><i><x/></i><i i="1"><x v="1"/></i></colItems><dataFields"#,
                ],
            ),
            (
                vec![sub("지역", true)],
                vec![
                    r#"compact="0" defaultSubtotal="1" subtotalTop="1""#,
                    r#"compact="0" outline="0" defaultSubtotal="0""#,
                    r#"<rowItems count="8"><i><x/></i><i r="1"><x/><x/></i><i r="1"><x v="1"/><x v="1"/></i><i><x v="1"/></i>"#,
                ],
            ),
        ] {
            let mut wb = book();
            let values = vec![value("금액", Aggregate::Sum, None), value("금액", Aggregate::Average, None)];
            let (p, text) = save(&mut wb, pivot(&["지역", "상품", "월"], None, values, subtotals.clone()));
            wb.set_input(0, 30, 1, r#"=GETPIVOTDATA("합계 : 금액",J1,"지역","서울")"#).unwrap();
            wb.save_xlsx(&path).unwrap();
            let xml = table_xml(&path);
            for part in parts {
                assert!(xml.contains(part), "{part}\n{xml}");
            }
            let mut back = Workbook::open_xlsx(&path).unwrap();
            let read = back.pivots()[0].clone();
            assert_eq!(read.subtotals, subtotals);
            assert_eq!(shown(&back, &read), text);
            let found = |wb: &Workbook| wb.value(0, 30, 1).unwrap();
            let expected = if subtotals.is_empty() { Scalar::Error("#REF!".into()) } else { Scalar::Number(90.0) };
            assert_eq!((found(&wb), found(&back)), (expected.clone(), expected.clone()));
            // Saved again as it was read, and refreshed.
            back.save_xlsx(&path).unwrap();
            assert_eq!(table_xml(&path), xml);
            back.refresh_pivots().unwrap();
            assert_eq!((shown(&back, &back.pivots()[0]), found(&back)), (text, expected));
            assert_eq!(p.extent, back.pivots()[0].extent);
        }
    }

    #[test]
    fn parent_percentages_and_column_items_are_written_and_read_back() {
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("parent.xlsx");
        let mut wb = book();
        let def = pivot(&["지역", "상품"], Some("월"), vec![value("금액", Aggregate::Sum, Some(ShowAs::PercentOfParentRow))], vec![sub("지역", false)]);
        let (p, _) = save(&mut wb, def);
        wb.save_xlsx(&path).unwrap();
        let xml = table_xml(&path);
        for part in [
            r#"numFmtId="10"><extLst><ext uri="{E15A36E0-9728-4e99-A89B-3F7291B0FE68}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"><x14:dataField pivotShowAs="percentOfParentRow"/></ext></extLst></dataField></dataFields>"#,
            r#"<colItems count="3"><i><x/></i><i><x v="1"/></i><i t="grand"><x/></i></colItems>"#,
        ] {
            assert!(xml.contains(part), "{part}\n{xml}");
        }
        let back = Workbook::open_xlsx(&path).unwrap();
        assert_eq!((&back.pivots()[0].values, &back.pivots()[0].subtotals), (&p.values, &p.subtotals));
        // Two values under a column field, and date groups: Excel works out
        // the items, the settings are kept.
        let mut two = p.clone();
        two.values = vec![value("금액", Aggregate::Sum, None), value("금액", Aggregate::Sum, Some(ShowAs::PercentOfParentColumn))];
        let (p, _) = save(&mut wb, two);
        wb.save_xlsx(&path).unwrap();
        let xml = table_xml(&path);
        assert!(!xml.contains("rowItems") && !xml.contains("colItems") && xml.contains("percentOfParentCol"), "{xml}");
        let back = Workbook::open_xlsx(&path).unwrap();
        assert_eq!((&back.pivots()[0].values, &back.pivots()[0].subtotals), (&p.values, &p.subtotals));
        let mut dated = pivot(&["지역", "월"], None, vec![value("금액", Aggregate::Sum, None)], vec![sub("지역", true)]);
        dated.id = p.id;
        dated.date_groups = vec![PivotDateGroup { field: "월".into(), group: DateGroup::Year }];
        save(&mut wb, dated);
        wb.save_xlsx(&path).unwrap();
        assert!(!table_xml(&path).contains("rowItems"));
        assert_eq!(Workbook::open_xlsx(&path).unwrap().pivots()[0].subtotals, [sub("지역", true)]);
    }

    #[test]
    fn projects_keep_subtotals_and_old_ones_have_none() {
        let mut wb = book();
        let plain = pivot(&["지역", "상품"], None, vec![value("금액", Aggregate::Sum, None)], vec![]);
        let json = serde_json::to_string(&plain).unwrap();
        assert!(!json.contains("subtotals"));
        assert!(serde_json::from_str::<PivotDef>(&json).unwrap().subtotals.is_empty());
        let (p, _) = save(&mut wb, PivotDef { subtotals: vec![sub("지역", false)], ..plain });
        let read: Vec<PivotDef> = serde_json::from_str(&serde_json::to_string(&wb.pivots()).unwrap()).unwrap();
        wb.set_pivots(read);
        // The lines are told from the cells again, for GETPIVOTDATA.
        assert_eq!((&wb.pivots()[0].subtotals, &wb.pivots()[0].lookup), (&p.subtotals, &p.lookup));
        assert_eq!(p.lookup.unwrap().rows[2].items, [("지역".to_string(), "부산".to_string())]);
    }
}
