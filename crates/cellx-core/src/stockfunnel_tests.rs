use super::*;
use crate::extras::Chart;
use crate::Workbook;

fn book(rows: &[&[&str]]) -> Workbook {
    let mut wb = Workbook::new().unwrap();
    let cells: Vec<_> = rows.iter().enumerate()
        .flat_map(|(i, r)| r.iter().enumerate().map(move |(j, v)| (i as i32 + 1, j as i32 + 1, v.to_string())))
        .collect();
    wb.set_inputs(0, &cells).unwrap();
    wb
}

fn range(r1: i32, c1: i32) -> CellRange {
    CellRange { r0: 1, c0: 1, r1, c1 }
}

fn prices() -> Workbook {
    book(&[
        &["날짜", "거래량", "시가", "고가", "저가", "종가"],
        &["2026-01-05", "100", "10", "15", "8", "12"],
        &["2026-01-06", "0", "12", "13", "9", "10"],
        &["2026-01-07", "", "", "14", "10", "11"],
    ])
}

fn part(wb: &Workbook, name: &str) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(wb.xlsx_bytes().unwrap())).unwrap();
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut zip.by_name(name).unwrap(), &mut xml).unwrap();
    xml
}

fn chart_part(wb: &Workbook) -> String {
    part(wb, "xl/charts/chart1.xml")
}

/// `CELLX_CHART_OUT=dir` keeps the files, to open them in other programs.
fn reopen(wb: &Workbook, name: &str) -> Workbook {
    let dir = std::env::var("CELLX_CHART_OUT").map(std::path::PathBuf::from).unwrap_or_else(|_| crate::project::new_work_dir().unwrap());
    let path = dir.join(format!("{name}.xlsx"));
    wb.save_xlsx(&path).unwrap();
    Workbook::open_xlsx(&path).unwrap()
}

fn groups(xml: &str) -> Vec<(String, usize)> {
    let doc = roxmltree::Document::parse(xml).unwrap();
    let plot = doc.descendants().find(|n| n.has_tag_name("plotArea")).unwrap();
    plot.children().filter(|n| n.tag_name().name().ends_with("Chart"))
        .map(|g| (g.tag_name().name().to_string(), g.children().filter(|n| n.has_tag_name("ser")).count()))
        .collect()
}

#[test]
fn the_four_stock_charts_are_written_as_excel_s_and_read_back() {
    for (kind, last, volume, n) in [
        (ChartKind::StockHlc, "C", false, 3),
        (ChartKind::StockOhlc, "D", false, 4),
        (ChartKind::StockVhlc, "D", true, 3),
        (ChartKind::StockVohlc, "E", true, 4),
    ] {
        let columns = kind.stock_series().unwrap() as i32 + 1;
        let header = ["날짜", "a", "b", "c", "d", "e"];
        let rows: Vec<Vec<String>> = vec![
            header[..columns as usize].iter().map(|s| s.to_string()).collect(),
            (0..columns).map(|i| if i == 0 { "2026-01-05".into() } else { "5".into() }).collect(),
            (0..columns).map(|i| if i == 0 { "2026-01-06".into() } else { "6".into() }).collect(),
        ];
        let rows: Vec<Vec<&str>> = rows.iter().map(|r| r.iter().map(String::as_str).collect()).collect();
        let mut wb = book(&rows.iter().map(Vec::as_slice).collect::<Vec<_>>());
        // Three rows and up to six columns: series stay in columns, as Excel wants.
        let c = wb.add_chart(0, kind, range(3, columns)).unwrap();
        assert!(!c.series_in_rows);
        let data = wb.chart_data(c.id).unwrap();
        assert_eq!((data.series.len(), data.categories.len(), data.note.clone()), (kind.stock_series().unwrap(), 2, None), "{last}");
        let xml = chart_part(&wb);
        let mut want = vec![("stockChart".to_string(), n)];
        if volume {
            want.insert(0, ("barChart".to_string(), 1));
        }
        assert_eq!(groups(&xml), want);
        assert!(xml.contains("<c:hiLowLines>"));
        assert_eq!(xml.contains("<c:upDownBars>"), matches!(kind, ChartKind::StockOhlc | ChartKind::StockVohlc));
        assert_eq!(xml.contains(r#"<c:crosses val="max"/>"#), volume);
        let back = reopen(&wb, &format!("stock-{n}-{volume}"));
        let b = back.charts(0).remove(0);
        assert_eq!((b.kind, b.range.as_str(), b.secondary_axis_series.len()), (kind, c.range.as_str(), 0));
        assert_eq!(back.chart_data(b.id).unwrap().series, data.series);
        // Unchanged, the file's part is written as it was.
        assert_eq!(chart_part(&back), xml);
        assert_eq!(crate::project::format_version_for(&wb), 4);
    }
}

#[test]
fn a_stock_chart_from_a_file_keeps_its_formatting_when_edited() {
    let mut wb = prices();
    let c = wb.add_chart(0, ChartKind::StockVohlc, range(3, 6)).unwrap();
    // Another program's colors.
    let xml = chart_part(&wb).replace(r#"<a:srgbClr val="4472C4"/>"#, r#"<a:srgbClr val="AA00BB"/>"#).replace(r#"<a:srgbClr val="FFFFFF"/>"#, r#"<a:srgbClr val="FF0000"/>"#);
    let mut back = reopen(&wb, "stock-look");
    let mut b = back.charts(0).remove(0);
    b.original = crate::chartkeep::keep(&b, xml, Vec::new(), Default::default(), &back.model().workbook.theme.clone());
    back.charts[0] = b.clone();
    // A new title, labels and one more row.
    b.title = "주가".into();
    b.value_axis_title = "거래량".into();
    b.data_labels = true;
    b.range = "A1:F4".into();
    back.update_chart(b.clone()).unwrap();
    let out = chart_part(&back);
    assert!(out.contains("AA00BB") && out.contains("FF0000") && out.contains("주가") && out.contains("거래량"));
    assert!(out.contains("$F$2:$F$4") && out.contains("<c:upDownBars>"));
    assert_eq!(groups(&out), [("barChart".to_string(), 1), ("stockChart".to_string(), 4)]);
    assert_eq!(reopen(&back, "stock-look-2").charts(0)[0].kind, ChartKind::StockVohlc);
    // Starting elsewhere, the series keep their places and colors.
    b.range = "A2:F4".into();
    back.update_chart(b.clone()).unwrap();
    let out = chart_part(&back);
    assert!(out.contains("AA00BB") && out.contains("FF0000"));
    assert_eq!(groups(&out), [("barChart".to_string(), 1), ("stockChart".to_string(), 4)]);
    // Turned into lines, it is no longer a stock chart.
    b.kind = ChartKind::Line;
    back.update_chart(b.clone()).unwrap();
    assert!(!chart_part(&back).contains("stockChart"));
    assert_eq!(c.kind, ChartKind::StockVohlc);
}

#[test]
fn stock_columns_of_the_wrong_number_or_order_are_told() {
    let mut wb = prices();
    let e = wb.add_chart(0, ChartKind::StockHlc, range(6, 6)).unwrap_err().to_string();
    assert!(e.contains("고가, 저가, 종가"), "{e}");
    // 거래량, 시가, 고가 read as 고가, 저가, 종가.
    let c = wb.add_chart(0, ChartKind::StockHlc, range(4, 4)).unwrap();
    assert_eq!(wb.chart_data(c.id).unwrap().note.as_deref(), Some("stock_order"));
    let ok = wb.add_chart(0, ChartKind::StockVohlc, range(4, 6)).unwrap();
    assert_eq!(wb.chart_data(ok.id).unwrap().note, None);
    assert!(wb.update_chart(Chart { kind: ChartKind::StockOhlc, ..ok.clone() }).is_err());

    // A column deleted later: told, and saved as lines that stay a stock chart.
    wb.delete_chart(c.id).unwrap();
    wb.delete_columns(0, 3, 2).unwrap();
    let data = wb.chart_data(ok.id).unwrap();
    assert_eq!(data.note.as_deref(), Some("stock_count"));
    let xml = chart_part(&wb);
    assert!(xml.contains("<c:lineChart>") && !xml.contains("stockChart"));
    let back = reopen(&wb, "stock-short");
    let b = back.charts(0).remove(0);
    assert_eq!(b.kind, ChartKind::StockVohlc);
    assert!(b.original.is_none());
    assert_eq!(back.chart_data(b.id).unwrap().note.as_deref(), Some("stock_count"));
}

#[test]
fn a_funnel_is_saved_as_centred_stacked_bars() {
    let mut wb = book(&[&["단계", "인원"], &["방문", "100"], &["가입", "40"], &["문의", "-5"], &["결제", "0"], &["재구매", ""]]);
    let mut c = wb.add_chart(0, ChartKind::Funnel, range(6, 2)).unwrap();
    assert!(!c.legend);
    c.data_labels = true;
    wb.update_chart(c.clone()).unwrap();
    let data = wb.chart_data(c.id).unwrap();
    assert_eq!(data.series[0].values, [Some(100.0), Some(40.0), None, Some(0.0), None]);
    assert_eq!((data.note.as_deref(), data.title.as_str()), (Some("negative"), "인원"));
    let xml = chart_part(&wb);
    assert!(xml.contains(r#"<c:barDir val="bar"/><c:grouping val="stacked"/>"#) && xml.contains(r#"<c:orientation val="maxMin"/>"#));
    assert!(xml.contains(r#"<c:max val="100"/><c:min val="0"/>"#) && !xml.contains("majorGridlines"));
    // The base of 40 starts at 30.
    assert!(xml.contains(r#"<c:pt idx="1"><c:v>30</c:v></c:pt>"#), "{xml}");
    let back = reopen(&wb, "funnel");
    let b = back.charts(0).remove(0);
    assert_eq!((b.kind, b.range.as_str(), b.data_labels), (ChartKind::Funnel, "A1:B6", true));
    assert_eq!(back.chart_data(b.id).unwrap().series[0].values, data.series[0].values);
    assert_eq!(chart_part(&back), xml);
    assert_eq!(crate::project::format_version_for(&wb), 4);
}
