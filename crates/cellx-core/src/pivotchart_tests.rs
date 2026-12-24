use super::*;
use crate::chartkeep::tests::{check_schema, saved};
use crate::extras::{Aggregate, PivotSort, PivotSource, PivotSubtotal};
use crate::objects::tests::{model_book, model_pivot};

const DATA: [[&str; 3]; 7] =
    [["지역", "상품", "금액"], ["서울", "A", "10"], ["서울", "B", "60"], ["부산", "A", "30"], ["부산", "B", "80"], ["부산", "C", "5"], ["대구", "A", "7"]];

fn book() -> Workbook {
    let mut wb = Workbook::new().unwrap();
    let cells: Vec<_> =
        DATA.iter().enumerate().flat_map(|(i, r)| r.iter().enumerate().map(move |(j, v)| (i as i32 + 1, j as i32 + 1, v.to_string()))).collect();
    wb.set_inputs(0, &cells).unwrap();
    wb
}

fn pivot(rows: &[&str], columns: Option<&str>) -> PivotDef {
    PivotDef { source: PivotSource::Range { range: "Sheet1!A1:C7".into() }, ..model_pivot(rows, columns, &[("금액", Aggregate::Sum)], 5) }
}

fn at(r: i32, c: i32) -> CellRange {
    CellRange { r0: r, c0: c, r1: r, c1: c }
}

/// Categories, then "series: values".
fn drawn(wb: &Workbook, id: u32) -> (Vec<String>, Vec<String>) {
    let d = wb.chart_data(id).unwrap();
    let series = d
        .series
        .iter()
        .map(|s| format!("{}: {}", s.name, s.values.iter().map(|v| v.map_or("-".into(), |v| v.to_string())).collect::<Vec<_>>().join(" ")))
        .collect();
    (d.categories, series)
}

fn chart_part(wb: &Workbook) -> String {
    saved(wb).remove("xl/charts/chart1.xml").unwrap()
}

fn reopened(wb: &Workbook) -> Workbook {
    let path = crate::project::new_work_dir().unwrap().join("b.xlsx");
    std::fs::write(&path, wb.xlsx_bytes().unwrap()).unwrap();
    Workbook::open_xlsx(&path).unwrap()
}

#[test]
fn a_pivot_chart_shows_the_items_and_follows_the_pivot() {
    let mut wb = book();
    let p = wb.save_pivot(pivot(&["지역"], Some("상품")), false).unwrap();
    // The insert command with any cell of the pivot.
    let c = wb.add_chart(0, ChartKind::Column, at(p.row + 2, p.col)).unwrap();
    assert_eq!((c.pivot, c.range.as_str()), (Some(p.id), "E2:H5"));
    assert!(c.anchor.col > p.col + p.extent.1);
    let all = (vec!["대구".to_string(), "부산".into(), "서울".into()], vec!["A: 7 30 10".to_string(), "B: - 80 60".into(), "C: - 5 -".into()]);
    assert_eq!(drawn(&wb, c.id), all);
    wb.update_chart(Chart { title: "매출".into(), kind: ChartKind::Line, data_labels: true, secondary_axis_series: vec![2], range: "A1:B2".into(), series_in_rows: true, pivot: None, ..c.clone() }).unwrap();
    // A filter leaves fewer rows and columns, and the settings stay.
    wb.set_pivot_filters(&[p.id], "지역", Some(vec!["서울".into()])).unwrap();
    assert_eq!(drawn(&wb, c.id), (vec!["서울".into()], vec!["A: 10".into(), "B: 60".into()]));
    let now = wb.charts(0).remove(0);
    assert_eq!((now.title.as_str(), now.kind, now.data_labels, now.range.as_str()), ("매출", ChartKind::Line, true, "E2:G3"));
    assert_eq!((now.pivot, now.series_in_rows, &now.secondary_axis_series[..]), (Some(p.id), false, &[2][..]));
    // Also an edit while the third series is away.
    wb.update_chart(Chart { legend: false, ..now }).unwrap();
    wb.undo().unwrap();
    wb.undo().unwrap();
    assert_eq!(drawn(&wb, c.id), all);
    // New source rows, another order and another layout.
    wb.set_inputs(0, &[(7, 3, "700".into())]).unwrap();
    wb.refresh_pivots().unwrap();
    assert_eq!(drawn(&wb, c.id).1[0], "A: 700 30 10");
    let def = wb.pivots().remove(0);
    let def = wb.save_pivot(PivotDef { sort: Some(PivotSort { value: 0, descending: true }), columns: None, ..def }, false).unwrap();
    assert_eq!(drawn(&wb, c.id), (vec!["대구".into(), "부산".into(), "서울".into()], vec!["합계 : 금액: 700 115 70".into()]));
    // Moved by an insertion above it.
    wb.insert_rows(0, 1, 2).unwrap();
    wb.refresh_pivots().unwrap();
    assert_eq!(drawn(&wb, c.id).1, ["합계 : 금액: 700 115 70"]);
    // A filter that leaves nothing, and back.
    wb.set_pivot_filters(&[def.id], "지역", Some(vec!["없음".into()])).unwrap();
    assert!(drawn(&wb, c.id).0.is_empty());
    assert_eq!(reopened(&wb).charts(0).len(), 1);
    wb.set_pivot_filters(&[def.id], "지역", None).unwrap();
    assert_eq!(drawn(&wb, c.id).0.len(), 3);
}

#[test]
fn an_empty_column_axis_keeps_its_chart() {
    let mut wb = book();
    let p = wb.save_pivot(pivot(&["지역"], Some("상품")), false).unwrap();
    let c = wb.add_pivot_chart(p.id, ChartKind::Column).unwrap();
    wb.set_pivot_filters(&[p.id], "지역", Some(vec!["없음".into()])).unwrap();
    let d = wb.chart_data(c.id).unwrap();
    assert_eq!((d.categories.len(), d.series.len()), (0, 1));
    check_schema(&chart_part(&wb)).unwrap();
    let back = reopened(&wb);
    assert_eq!(back.charts(0).len(), 1);
}

#[test]
fn kinds_a_pivot_cannot_feed_are_refused() {
    let mut wb = book();
    let p = wb.save_pivot(pivot(&["지역"], None), false).unwrap();
    for kind in [ChartKind::Scatter, ChartKind::Bubble, ChartKind::Histogram, ChartKind::Waterfall, ChartKind::BoxPlot] {
        let e = wb.add_chart(0, kind, at(p.row, p.col)).unwrap_err().to_string();
        assert!(e.contains("피벗 테이블의 데이터로 만들 수 없습니다"), "{e}");
    }
    let c = wb.add_chart(0, ChartKind::Pie, at(p.row, p.col)).unwrap();
    assert!(wb.update_chart(Chart { kind: ChartKind::Scatter, ..c.clone() }).is_err());
    wb.update_chart(Chart { kind: ChartKind::Radar, ..c }).unwrap();
    // Cells beyond the pivot make an ordinary chart.
    let c = wb.add_chart(0, ChartKind::Scatter, CellRange { r0: p.row, c0: p.col, r1: p.row + 9, c1: p.col + 1 }).unwrap();
    assert_eq!(c.pivot, None);
}

#[test]
fn subtotals_are_left_out_and_row_fields_are_levels() {
    let mut wb = book();
    for top in [false, true] {
        let def = PivotDef { subtotals: vec![PivotSubtotal { field: "지역".into(), top }], ..pivot(&["지역", "상품"], None) };
        let id = wb.pivots().first().map_or(0, |p| p.id);
        let p = wb.save_pivot(PivotDef { id, ..def }, false).unwrap();
        if wb.charts(0).is_empty() {
            wb.add_pivot_chart(p.id, ChartKind::Column).unwrap();
        }
        let id = wb.charts(0)[0].id;
        let (cats, series) = drawn(&wb, id);
        assert_eq!(cats, ["대구 - A", "부산 - A", "부산 - B", "부산 - C", "서울 - A", "서울 - B"]);
        assert_eq!(series, ["합계 : 금액: 7 30 80 5 10 60"]);
        let d = wb.chart_data(id).unwrap();
        assert_eq!(d.pivot.unwrap().levels[0], ["대구", "부산", "부산", "부산", "서울", "서울"]);
        let xml = chart_part(&wb);
        check_schema(&xml).unwrap();
        let cells = if top { "(Sheet1!$G$3,Sheet1!$G$5:$G$7,Sheet1!$G$9:$G$10)" } else { "(Sheet1!$G$2,Sheet1!$G$4:$G$6,Sheet1!$G$8:$G$9)" };
        assert!(xml.contains(&format!("<c:f>{cells}</c:f>")), "{xml}");
        assert!(xml.contains(r#"<c:lvl><c:pt idx="0"><c:v>대구</c:v></c:pt><c:pt idx="1"><c:v>부산</c:v></c:pt><c:pt idx="4"><c:v>서울</c:v></c:pt></c:lvl></c:multiLvlStrCache>"#), "{xml}");
        // The same from the file, and after a refresh there.
        let mut back = reopened(&wb);
        let c = back.charts(0).remove(0);
        assert_eq!(c.pivot, Some(back.pivots()[0].id));
        assert_eq!(drawn(&back, c.id), (cats.clone(), series.clone()));
        assert_eq!(chart_part(&back), xml);
        back.refresh_pivots().unwrap();
        assert_eq!(drawn(&back, c.id), (cats, series));
    }
}

#[test]
fn a_collapsed_group_is_a_point() {
    let line = |offset: i32, items: &[&str]| PivotLine { offset, items: items.iter().map(|i| ("f".to_string(), i.to_string())).collect(), data: None };
    let lines = [line(1, &["a"]), line(2, &["b"]), line(3, &["b", "x"]), line(4, &["b", "y"]), line(5, &["b"]), line(6, &[])];
    assert_eq!(leaves(&lines).iter().map(|l| l.offset).collect::<Vec<_>>(), [1, 3, 4]);
    let mut wb = book();
    for top in [false, true] {
        let id = wb.pivots().first().map_or(0, |p| p.id);
        let def = PivotDef { id, subtotals: vec![PivotSubtotal { field: "지역".into(), top }], ..pivot(&["지역", "상품"], None) };
        let p = wb.save_pivot(def, false).unwrap();
        let c = wb.add_pivot_chart(p.id, ChartKind::Column).unwrap();
        wb.set_pivot_collapsed(p.id, crate::pivot_drill::PivotCollapseChange::Item { field: "지역".into(), item: "부산".into(), collapsed: true }).unwrap();
        let shown = (vec!["대구 - A".to_string(), "부산".into(), "서울 - A".into(), "서울 - B".into()], vec!["합계 : 금액: 7 115 10 60".to_string()]);
        assert_eq!(drawn(&wb, c.id), shown);
        let xml = chart_part(&wb);
        check_schema(&xml).unwrap();
        let back = reopened(&wb);
        assert_eq!(drawn(&back, back.charts(0)[0].id), shown);
        wb.delete_chart(c.id).unwrap();
    }
}

#[test]
fn hidden_rows_of_a_pivot_with_subtotals_are_its_own() {
    let mut wb = book();
    let def = PivotDef { subtotals: vec![PivotSubtotal { field: "지역".into(), top: false }], ..pivot(&["지역", "상품"], None) };
    let p = wb.save_pivot(def, false).unwrap();
    let c = wb.add_pivot_chart(p.id, ChartKind::Column).unwrap();
    // Row 4 is 부산 A: the second point, the third line.
    wb.set_hidden(0, crate::refs::Axis::Row, 4, 4, true).unwrap();
    assert_eq!(wb.chart_data(c.id).unwrap().hidden_points, [1]);
}

#[test]
fn deleting_the_pivot_leaves_an_ordinary_chart() {
    let mut wb = book();
    let p = wb.save_pivot(pivot(&["지역"], None), true).unwrap();
    let name = wb.sheet_names()[p.sheet as usize].clone();
    let c = wb.add_pivot_chart(p.id, ChartKind::Column).unwrap();
    wb.delete_pivot(p.id).unwrap();
    let left = wb.charts(p.sheet).remove(0);
    assert_eq!((left.pivot, left.range.as_str(), left.id), (None, "A3:B6", c.id));
    assert!(!chart_part(&wb).contains("pivotSource"));
    // It is a chart like others: its range can be changed.
    wb.update_chart(Chart { range: "Sheet1!B1:C7".into(), ..left }).unwrap();
    assert_eq!(drawn(&wb, c.id).0.len(), 6);
    wb.undo().unwrap();
    wb.undo().unwrap();
    assert_eq!(wb.charts(p.sheet)[0].pivot, Some(p.id));
    assert_eq!(drawn(&wb, c.id).1, ["합계 : 금액: 7 115 70"]);
    // So does deleting its sheet, for a chart elsewhere.
    let at = wb.charts.iter().position(|x| x.id == c.id).unwrap();
    wb.charts[at].sheet = 0;
    wb.follow_pivot(&wb.pivots()[0].clone());
    assert_eq!(wb.charts(0)[0].range, format!("{name}!A3:B6"));
    wb.delete_sheet(p.sheet).unwrap();
    assert_eq!(wb.charts(0)[0].pivot, None);
}

#[test]
fn renaming_and_copying_a_sheet_keep_the_link() {
    let mut wb = book();
    let p = wb.save_pivot(pivot(&["지역"], None), true).unwrap();
    let c = wb.add_pivot_chart(p.id, ChartKind::Column).unwrap();
    wb.rename_sheet(p.sheet, "내 피벗").unwrap();
    assert!(chart_part(&wb).contains("<c:name>[]내 피벗!피벗 테이블1</c:name><c:fmtId val=\"0\"/>"));
    let copy = wb.copy_sheet(p.sheet, p.sheet + 1).unwrap();
    let c2 = wb.charts(copy).remove(0);
    let p2 = wb.pivots().into_iter().find(|x| x.sheet == copy).unwrap();
    assert!(p2.id != p.id && c2.pivot == Some(p2.id));
    assert_eq!(drawn(&wb, c2.id), drawn(&wb, c.id));
    // Each follows its own pivot.
    wb.set_pivot_filters(&[p2.id], "지역", Some(vec!["서울".into()])).unwrap();
    assert_eq!((drawn(&wb, c2.id).0.len(), drawn(&wb, c.id).0.len()), (1, 3));
    let back = reopened(&wb);
    for (s, id) in [(p.sheet, c.id), (copy, c2.id)] {
        let read = back.charts(s).remove(0);
        assert_eq!(back.chart_pivot(&read).unwrap().sheet, s);
        assert_eq!(drawn(&back, read.id), drawn(&wb, id));
    }
    // A chart on a sheet of its own keeps showing the pivot elsewhere.
    let at = wb.charts.iter().position(|x| x.id == c.id).unwrap();
    wb.charts[at].sheet = 0;
    let copy = wb.copy_sheet(0, 1).unwrap();
    assert_eq!(wb.charts(copy)[0].pivot, Some(p.id));
}

#[test]
fn projects_keep_the_link_of_every_pivot() {
    let mut wb = model_book();
    assert!(crate::project::format_version_for(&wb) < 4);
    let p = wb.save_pivot(model_pivot(&["customers[region]"], Some("products[category]"), &[("sales[amount]", Aggregate::Sum)], 5), false).unwrap();
    wb.set_inputs(0, &[(20, 1, "a".into()), (21, 1, "3".into())]).unwrap();
    wb.add_chart(0, ChartKind::Column, CellRange { r0: 20, c0: 1, r1: 21, c1: 1 }).unwrap();
    let c = wb.add_pivot_chart(p.id, ChartKind::Bar).unwrap();
    assert_eq!(crate::project::format_version_for(&wb), 4);
    // Excel gets the pivot as cells, and the chart as an ordinary one of them.
    let parts = saved(&wb);
    assert!(!parts.contains_key("xl/pivotTables/pivotTable1.xml"));
    let xml = &parts["xl/charts/chart2.xml"];
    check_schema(xml).unwrap();
    assert!(!xml.contains("pivotSource"));
    assert!(reopened(&wb).charts(0).iter().all(|c| c.pivot.is_none()));
    let path = crate::project::new_work_dir().unwrap().join("p.cellx");
    crate::project::save_project(&mut wb, &path).unwrap();
    let mut back = crate::project::open_project(&path).unwrap();
    let read = back.charts(0);
    assert_eq!(read.iter().map(|c| c.pivot).collect::<Vec<_>>(), [None, Some(p.id)]);
    assert_eq!((read[1].kind, read[1].range.as_str()), (ChartKind::Bar, c.range.as_str()));
    assert_eq!(drawn(&back, read[1].id), drawn(&wb, c.id));
    back.set_pivot_filters(&[p.id], "customers[region]", Some(vec!["서울".into()])).unwrap();
    assert_eq!(drawn(&back, read[1].id).0, ["서울"]);
}

/// The workbook as Excel would name things: another table name, a book name,
/// the field buttons and a color of the user's.
fn from_excel(wb: &Workbook) -> Workbook {
    let bytes = wb.xlsx_bytes().unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let path = crate::project::new_work_dir().unwrap().join("excel.xlsx");
    let mut out = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    for i in 0..zip.len() {
        use std::io::{Read, Write};
        let mut f = zip.by_index(i).unwrap();
        let name = f.name().unwrap().to_string();
        let mut data = Vec::new();
        f.read_to_end(&mut data).unwrap();
        if name.ends_with(".xml") {
            let text = String::from_utf8(data).unwrap().replace("피벗 테이블1", "PivotTable7");
            let text = text
                .replace("<c:name>[]", "<c:name>[보고서.xlsx]")
                .replace(r#"<c:fmtId val="0"/>"#, r#"<c:fmtId val="3"/>"#)
                .replace("4472C4", "123456")
                .replace("<c:plotArea>", r#"<c:pivotFmts><c:pivotFmt><c:idx val="0"/></c:pivotFmt></c:pivotFmts><c:plotArea>"#)
                .replace("</c:chartSpace>", r#"<c:extLst><c:ext uri="{781A3756-C4B2-4CAC-9D66-4F8BD8637D16}" xmlns:c14="http://schemas.microsoft.com/office/drawing/2007/8/2/chart"><c14:pivotOptions><c14:dropZonesVisible val="1"/></c14:pivotOptions></c:ext></c:extLst></c:chartSpace>"#);
            data = text.into_bytes();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(&data).unwrap();
    }
    out.finish().unwrap();
    Workbook::open_xlsx(&path).unwrap()
}

#[test]
fn a_chart_part_with_a_pivot_source_keeps_its_formatting() {
    let mut wb = book();
    let p = wb.save_pivot(pivot(&["지역"], None), false).unwrap();
    wb.add_pivot_chart(p.id, ChartKind::Column).unwrap();
    let mut back = from_excel(&wb);
    let c = back.charts(0).remove(0);
    let p = back.pivots().remove(0);
    assert_eq!(c.pivot, Some(p.id));
    // CellX writes the table under its own name, so the chart must name that.
    let xml = chart_part(&back);
    check_schema(&xml).unwrap();
    assert!(xml.contains("<c:name>[보고서.xlsx]Sheet1!피벗 테이블1</c:name><c:fmtId val=\"3\"/>"), "{xml}");
    assert!(xml.contains("c14:dropZonesVisible") && xml.contains("pivotFmts") && xml.contains("123456"));
    // Fewer rows: the references change, the formatting stays.
    back.set_pivot_filters(&[p.id], "지역", Some(vec!["서울".into(), "부산".into()])).unwrap();
    let xml = chart_part(&back);
    check_schema(&xml).unwrap();
    assert!(xml.contains("<c:f>Sheet1!$F$2:$F$3</c:f>") && xml.contains(r#"<c:ptCount val="2"/>"#), "{xml}");
    assert!(xml.contains("c14:dropZonesVisible") && xml.contains("123456") && xml.contains("[보고서.xlsx]Sheet1!피벗 테이블1"));
    // Subtotals between the points.
    let def = back.pivots().remove(0);
    let subtotals = vec![PivotSubtotal { field: "지역".into(), top: false }];
    back.save_pivot(PivotDef { rows: vec!["지역".into(), "상품".into()], subtotals, ..def }, false).unwrap();
    let xml = chart_part(&back);
    check_schema(&xml).unwrap();
    assert!(xml.contains("<c:f>(Sheet1!$G$2:$G$4,Sheet1!$G$6:$G$7)</c:f>") && xml.contains("multiLvlStrRef") && xml.contains("123456"), "{xml}");
    // Without its pivot it is an ordinary chart, still formatted.
    back.delete_pivot(p.id).unwrap();
    let xml = chart_part(&back);
    check_schema(&xml).unwrap();
    assert!(!xml.contains("pivotSource") && !xml.contains("pivotFmts") && !xml.contains("pivotOptions") && xml.contains("123456"), "{xml}");
}

#[test]
fn source_names_are_matched_however_excel_quotes_them() {
    for (source, sheet) in [("[a.xlsx]내 시트!T1", "내 시트"), ("'[a.xlsx]내 시트'!T1", "내 시트"), ("[]Sheet1!t1", "sheet1"), ("Sheet1!T1", "Sheet1")] {
        assert!(names_table(source, sheet, "T1"), "{source}");
    }
    assert!(!names_table("[a.xlsx]My Sheet1!T1", "Sheet1", "T1"));
    assert!(!names_table("[a.xlsx]Sheet1!T11", "Sheet1", "T1"));
}

/// 차트 서식 of a pivot chart, just set and read from a file, survives a refresh.
#[test]
fn formatting_stays_when_the_pivot_changes() {
    use crate::chartkeep::format::ChartFormat;
    let mut wb = book();
    let p = wb.save_pivot(pivot(&["지역"], Some("상품")), false).unwrap();
    let c = wb.add_chart(0, ChartKind::Column, at(p.row + 2, p.col)).unwrap();
    let json = r##"{"series":{"1":{"fill":"#112233"}},"gap_width":50,"value_axis":{"max":900,"major_grid":{"color":"#445566"}},"legend_position":"r"}"##;
    wb.update_chart(Chart { format: Some(serde_json::from_str::<ChartFormat>(json).unwrap()), ..c.clone() }).unwrap();
    let check = |wb: &Workbook| {
        let look = wb.chart_data(wb.charts(0)[0].id).unwrap().look.unwrap();
        assert_eq!(look.series[1].as_ref().unwrap().fill.as_deref(), Some("#112233"));
        assert_eq!((look.gap_width, look.value_axis.max, look.legend_position.as_deref()), (Some(50.0), Some(900.0), Some("r")));
        assert_eq!(look.value_axis.major_grid.unwrap().color.as_deref(), Some("#445566"));
        let xml = chart_part(wb);
        check_schema(&xml).unwrap();
        assert!(["112233", r#"gapWidth val="50""#, r#"max val="900""#, "445566"].iter().all(|t| xml.contains(t)), "{xml}");
    };
    check(&wb);
    let mut back = reopened(&wb);
    for wb in [&mut wb, &mut back] {
        wb.set_inputs(0, &[(7, 1, "광주".into()), (7, 3, "700".into())]).unwrap();
        wb.refresh_pivots().unwrap();
        assert_eq!(wb.chart_data(wb.charts(0)[0].id).unwrap().categories.len(), 3);
        check(wb);
        let id = wb.pivots()[0].id;
        wb.set_pivot_filters(&[id], "지역", Some(vec!["서울".into(), "광주".into()])).unwrap();
        check(wb);
    }
}
