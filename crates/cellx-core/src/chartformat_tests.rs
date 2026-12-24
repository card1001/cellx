use super::*;
use crate::chartkeep::tests::{all_charts, check_schema, keep_file, open, source, without, written};
use crate::workbook::{CellRange, Workbook};

fn to<T>(v: T) -> Option<Set<T>> {
    Some(Set::To(v))
}

fn text(v: &str) -> Option<Set<String>> {
    to(v.to_string())
}

type Change = (&'static str, fn(&mut ChartFormat));

const CHANGES: [Change; 21] = [
    ("fill", |f| {
        f.series.insert(0, SeriesFormat { fill: text("accent3-25"), ..Default::default() });
    }),
    ("no-fill", |f| {
        f.series.insert(0, SeriesFormat { fill: text("none"), line: text("#123456"), width: to(3.0), dash: text("dash"), ..Default::default() });
    }),
    ("line", |f| {
        f.series.insert(0, SeriesFormat { line: text("accent2+40"), width: to(1.5), dash: text("sysDot"), ..Default::default() });
    }),
    ("marker", |f| {
        f.series.insert(0, SeriesFormat { symbol: text("diamond"), size: to(9.0), ..Default::default() });
    }),
    ("no-marker", |f| {
        f.series.insert(0, SeriesFormat { symbol: text("none"), ..Default::default() });
    }),
    ("point", |f| {
        let p = SeriesFormat { fill: text("#00FF00"), line: text("tx1"), symbol: text("star"), ..Default::default() };
        f.series.insert(0, SeriesFormat { points: [(2, p.clone()), (0, p)].into(), ..Default::default() });
    }),
    ("auto", |f| {
        let auto = || Some(Set::Auto);
        f.series.insert(0, SeriesFormat { fill: auto(), line: auto(), width: Some(Set::Auto), dash: auto(), symbol: auto(), size: Some(Set::Auto), ..Default::default() });
        for a in [&mut f.value_axis, &mut f.category_axis] {
            *a = AxisFormat { min: Some(Set::Auto), max: Some(Set::Auto), step: Some(Set::Auto), log: Some(Set::Auto), format: auto(), reversed: Some(false), hidden: Some(false), ..Default::default() };
        }
        f.gap_width = Some(Set::Auto);
        f.overlap = Some(Set::Auto);
    }),
    ("gap", |f| {
        f.gap_width = to(40.0);
        f.overlap = to(15.0);
    }),
    ("scale", |f| f.value_axis = AxisFormat { min: to(-5.0), max: to(5000.0), step: to(1000.0), format: text("#,##0.0\"<원>\""), log: Some(Set::Auto), ..Default::default() }),
    ("x-scale", |f| f.category_axis = AxisFormat { min: to(-1.0), max: to(50.0), step: to(10.0), ..Default::default() }),
    ("log", |f| f.value_axis = AxisFormat { log: to(10.0), min: to(0.1), max: Some(Set::Auto), step: Some(Set::Auto), ..Default::default() }),
    ("backwards", |f| {
        f.value_axis = AxisFormat { reversed: Some(true), hidden: Some(true), ..Default::default() };
        f.category_axis = AxisFormat { reversed: Some(true), hidden: Some(true), ..Default::default() };
    }),
    ("grids", |f| {
        let line = GridFormat { show: Some(true), color: text("accent6"), width: to(2.25), dash: text("lgDashDot") };
        f.value_axis = AxisFormat { major_grid: GridFormat { show: Some(false), ..Default::default() }, minor_grid: line.clone(), ..Default::default() };
        f.category_axis = AxisFormat { major_grid: line, ..Default::default() };
    }),
    ("legend", |f| f.legend_position = Some("tr".into())),
    ("text", |f| {
        let t = |size: f64, color: &str| TextFormat { size: to(size), color: text(color), bold: Some(true) };
        f.title = t(20.0, "accent2");
        f.legend = t(12.0, "tx1");
        f.value_axis = AxisFormat { text: t(8.0, "accent1-50"), title: t(11.5, "#990000"), ..Default::default() };
        f.category_axis = AxisFormat { text: t(10.0, "#009900"), title: t(12.0, "tx2"), ..Default::default() };
        f.labels.text = t(7.5, "#000099");
    }),
    ("plain-text", |f| {
        let t = TextFormat { size: Some(Set::Auto), color: Some(Set::Auto), bold: Some(false) };
        f.title = t.clone();
        f.legend = t.clone();
        f.value_axis = AxisFormat { text: t.clone(), title: t.clone(), ..Default::default() };
        f.category_axis = f.value_axis.clone();
        f.labels.text = t;
    }),
    ("labels", |f| f.labels = LabelFormat { value: Some(false), category: Some(true), series: Some(true), percent: Some(true), position: text("ctr"), format: text("0.0%"), ..Default::default() }),
    ("labels-end", |f| f.labels = LabelFormat { category: Some(true), position: text("inEnd"), format: Some(Set::Auto), ..Default::default() }),
    ("labels-auto", |f| f.labels = LabelFormat { position: Some(Set::Auto), format: text("#,##0"), ..Default::default() }),
    ("areas", |f| {
        f.chart_area = AreaFormat { fill: text("accent4+80"), line: text("accent4"), width: to(2.25), dash: text("dash") };
        f.plot_area = AreaFormat { fill: text("bg1"), line: text("none"), ..Default::default() };
    }),
    ("reset", |f| {
        f.reset = true;
        f.plot_area.fill = text("#FAFAFA");
    }),
];

/// The labels change with them turned on, the titles with titles.
fn with(name: &str, change: fn(&mut ChartFormat), c: Chart) -> Chart {
    let mut f = ChartFormat::default();
    change(&mut f);
    let mut c = Chart { format: Some(f), ..c };
    c.data_labels |= name.starts_with("labels") || name.contains("text");
    if name.contains("text") {
        (c.category_axis_title, c.value_axis_title, c.title) = ("가로".into(), "세로".into(), "제목".into());
    }
    c
}

fn reopened(wb: &Workbook) -> Workbook {
    let path = crate::project::new_work_dir().unwrap().join("back.xlsx");
    std::fs::write(&path, wb.xlsx_bytes().unwrap()).unwrap();
    Workbook::open_xlsx(&path).unwrap()
}

/// A chart of every kind made in CellX.
fn own_charts() -> Workbook {
    let mut wb = Workbook::new().unwrap();
    let rows = [["월", "거래", "시가", "고가", "저가", "종가"], ["1월", "90", "30", "45", "20", "35"], ["2월", "70", "35", "55", "30", "50"], ["3월", "80", "50", "60", "40", "42"], ["4월", "60", "42", "48", "12", "20"]];
    let cells: Vec<_> = rows.iter().enumerate().flat_map(|(r, row)| row.iter().enumerate().map(move |(c, v)| (r as i32 + 1, c as i32 + 1, v.to_string()))).collect();
    wb.set_inputs(0, &cells).unwrap();
    use ChartKind::*;
    for kind in [Column, Bar, Line, Pie, Doughnut, Area, Scatter, Radar, Histogram, Waterfall, Bubble, BoxPlot, StockHlc, StockOhlc, StockVhlc, StockVohlc, Funnel] {
        let (c0, c1) = match kind {
            StockHlc => (4, 6),
            StockOhlc => (3, 6),
            StockVhlc => (3, 6),
            StockVohlc => (1, 6),
            Scatter | Bubble => (2, 4),
            _ => (1, 3),
        };
        wb.add_chart(0, kind, CellRange { r0: 1, c0, r1: 5, c1 }).unwrap();
    }
    wb
}

fn looks(wb: &Workbook) -> Vec<Option<ChartLook>> {
    all_charts(wb).iter().map(|c| wb.chart_data(c.id).unwrap().look).collect()
}

#[test]
fn every_setting_is_valid_and_drawn_the_same_after_saving() {
    let mut failed = Vec::new();
    let books: [(&str, fn() -> Workbook); 3] = [("xlsxwriter", || open("xlsxwriter")), ("openpyxl", || open("openpyxl")), ("own", own_charts)];
    for (book, make) in books {
        for (name, change) in CHANGES {
            let mut wb = make();
            for c in all_charts(&wb) {
                wb.update_chart(with(name, change, c)).unwrap();
            }
            keep_file(&wb, &format!("format-{book}-{name}"));
            let mut back = reopened(&wb);
            let kinds: Vec<_> = all_charts(&back).iter().map(|c| c.kind).collect();
            for (i, c) in all_charts(&wb).iter().enumerate() {
                let xml = written(&wb, c.id);
                if let Err(e) = check_schema(&xml) {
                    failed.push(format!("{book} {name} {:?}: {e}", c.kind));
                }
                let (now, then) = (&looks(&wb)[i], &looks(&back)[i]);
                let plain = |l: &Option<ChartLook>| {
                    let mut l = l.clone().unwrap_or_default();
                    // The labels each series is drawn with.
                    let all = l.labels.take().or(c.data_labels.then(|| LabelLook { value: true, ..Default::default() }));
                    let places = |k: ChartKind| match k {
                        ChartKind::Column | ChartKind::Bar => ["outEnd", "ctr"][usize::from(c.grouping != ChartGrouping::Clustered)],
                        ChartKind::Line | ChartKind::Scatter => "t",
                        ChartKind::Pie => "inEnd",
                        _ => "ctr",
                    };
                    l.series.resize(wb.chart_data(c.id).unwrap().series.len(), None);
                    for (i, s) in l.series.iter_mut().enumerate() {
                        let mut look = s.take().unwrap_or_default();
                        look.labels = look.labels.or(all.clone()).map(|l| LabelLook { position: l.position.filter(|p| p != places(c.kind_of(i))), ..l });
                        *s = Some(look);
                    }
                    l.series = if series_kind(c.kind) || c.kind == ChartKind::Histogram { l.series } else { Vec::new() };
                    l.series = l.series.into_iter().enumerate().map(|(i, s)| s.map(|s| seen(s, c.kind_of(i))).filter(|s| *s != SeriesLook::default())).collect();
                    while l.series.last() == Some(&None) {
                        l.series.pop();
                    }
                    l
                };
                if kinds[i] != c.kind || (book != "own" || !matches!(name, "auto")) && plain(now) != plain(then) {
                    failed.push(format!("{book} {name} {:?}:\n  {:?}\n  {:?}", c.kind, short(&plain(now)), short(&plain(then))));
                }
            }
            // Saved again without a change, the parts stay as they are.
            let first: Vec<String> = all_charts(&back).iter().map(|c| written(&back, c.id)).collect();
            back = reopened(&back);
            let again: Vec<String> = all_charts(&back).iter().map(|c| written(&back, c.id)).collect();
            assert_eq!(first, again, "{book} {name}");
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Without the settings that are not there, to read a failure.
fn short(l: &ChartLook) -> String {
    serde_json::to_string(l).unwrap()
}

/// A series look without what CellX's own charts say in the file but the app
/// draws by itself, and without what the kind does not show.
fn seen(mut s: SeriesLook, kind: ChartKind) -> SeriesLook {
    let palette = ["#4472C4", "#ED7D31", "#A5A5A5", "#404040"];
    let own = |c: &Option<String>| c.as_deref().is_some_and(|c| palette.contains(&c));
    if own(&s.fill) {
        s.fill = None;
    }
    if own(&s.line) || kind == ChartKind::Scatter {
        s.line = None;
    }
    if s.line_width == Some(3.0) || kind == ChartKind::Scatter {
        s.line_width = None;
    }
    if own(&s.marker) || (kind == ChartKind::Line || kind == ChartKind::Radar) && s.symbol.is_none() {
        s.marker = None;
    }
    // Markers take the color of the line in the app, and in the file by name.
    if s.symbol.is_some() && s.marker == s.line {
        s.marker = None;
    }
    if kind == ChartKind::Scatter {
        s.dash = None;
        s.symbol = s.symbol.filter(|x| x != "circle");
    }
    if s.size == Some(5.0) || s.symbol.is_none() {
        s.size = None;
    }
    // A point in the file repeats what it has from its series.
    let whole = SeriesLook { points: Default::default(), ..s.clone() };
    let own = |p: SeriesLook| SeriesLook {
        fill: p.fill.filter(|v| Some(v) != whole.fill.as_ref()),
        line: p.line.filter(|v| Some(v) != whole.line.as_ref()),
        line_width: p.line_width.filter(|v| Some(*v) != whole.line_width),
        dash: p.dash.filter(|v| Some(v) != whole.dash.as_ref()),
        marker: p.marker.filter(|v| Some(v) != whole.marker.as_ref()),
        symbol: p.symbol.filter(|v| Some(v) != whole.symbol.as_ref()),
        size: p.size.filter(|v| Some(*v) != whole.size),
        points: Default::default(),
        labels: None,
    };
    s.points = s.points.into_iter().map(|(i, p)| (i, own(seen(p, kind)))).collect();
    s
}

#[test]
fn a_setting_touches_only_its_own_elements() {
    let cases: [(&str, &[&str]); 8] = [
        ("areas", &["spPr"]),
        ("text", &["txPr", "rPr", "defRPr", "pPr", "dLbls"]),
        ("labels", &["dLbls"]),
        ("gap", &["gapWidth", "overlap"]),
        ("scale", &["scaling", "numFmt", "majorUnit"]),
        ("grids", &["majorGridlines", "minorGridlines"]),
        ("legend", &["legend"]),
        ("fill", &["spPr", "marker", "varyColors"]),
    ];
    for file in ["xlsxwriter", "openpyxl"] {
        for (name, touched) in cases {
            let mut wb = open(file);
            let change = CHANGES.iter().find(|c| c.0 == name).unwrap().1;
            for c in all_charts(&wb) {
                wb.update_chart(with("", change, c)).unwrap();
            }
            for c in all_charts(&wb) {
                assert_eq!(without(&source(&c), touched), without(&written(&wb, c.id), touched), "{file} {name} {:?}", c.kind);
            }
        }
    }
}

/// Settings of every sort at once, as a user might leave a chart; kept with
/// `CELLX_CHART_OUT` to look at in CellX and in other programs.
#[test]
fn settings_go_together() {
    let mut wb = own_charts();
    for (i, mut c) in wb.charts(0).into_iter().enumerate() {
        // Side by side, to be seen in other programs.
        c.anchor = crate::extras::Anchor { row: 8 + 14 * (i as i32 / 4), col: 1 + 5 * (i as i32 % 4), dx: 0.0, dy: 0.0, width: 400.0, height: 250.0, no_print: false };
        let mut f = ChartFormat::default();
        let shape = SeriesFormat { fill: text("accent5-25"), line: text("tx2"), width: to(1.5), dash: text("sysDash"), symbol: text("diamond"), size: to(8.0), points: [(1, SeriesFormat { fill: text("#C00000"), line: text("#C00000"), ..Default::default() })].into() };
        f.series.insert(0, shape);
        f.series.insert(1, SeriesFormat { fill: text("accent6"), line: text("accent6"), symbol: text("triangle"), ..Default::default() });
        f.gap_width = to(60.0);
        f.overlap = to(0.0);
        let grid = |color: &str, dash: &str| GridFormat { show: Some(true), color: text(color), dash: text(dash), ..Default::default() };
        f.value_axis = AxisFormat { min: to(0.0), max: to(100.0), step: to(25.0), format: text("0.0"), major_grid: grid("accent1+60", "dash"), minor_grid: grid("#E0E0E0", "solid"), ..Default::default() };
        f.category_axis = AxisFormat { reversed: Some(true), major_grid: grid("#BFBFBF", "sysDot"), ..Default::default() };
        f.legend_position = Some("r".into());
        let font = |size: f64, color: &str, bold| TextFormat { size: to(size), color: text(color), bold: Some(bold) };
        f.title = font(18.0, "accent2-25", true);
        f.legend = font(8.0, "tx2", false);
        f.value_axis.text = font(8.0, "#C00000", true);
        f.category_axis.text = font(10.0, "accent6-50", false);
        f.value_axis.title = font(11.0, "accent1", true);
        f.labels = LabelFormat { category: Some(true), percent: Some(true), position: text(if c.kind == ChartKind::Pie { "outEnd" } else { "inEnd" }), format: text("0.0"), text: font(7.0, "#7030A0", true), ..Default::default() };
        f.chart_area = AreaFormat { fill: text("#FFFBF0"), line: text("accent4"), width: to(1.5), ..Default::default() };
        f.plot_area = AreaFormat { fill: text("#F0F6FF"), line: text("#7F7F7F"), ..Default::default() };
        wb.update_chart(Chart { format: Some(f), title: format!("{:?}", c.kind), data_labels: true, value_axis_title: "금액".into(), ..c }).unwrap();
    }
    keep_file(&wb, "together");
    let back = reopened(&wb);
    for (now, then) in all_charts(&wb).iter().zip(all_charts(&back)) {
        assert_eq!(check_schema(&written(&wb, now.id)), Ok(()), "{:?}", now.kind);
        let axis = |wb: &Workbook, id| wb.chart_data(id).unwrap().look.unwrap().value_axis;
        assert_eq!(axis(&wb, now.id), axis(&back, then.id), "{:?}", now.kind);
    }
}

/// A column is deleted, and comes back: the settings stay
/// with their series.
#[test]
fn settings_follow_their_series() {
    let mut wb = open("xlsxwriter");
    let c = wb.charts(0)[0].clone();
    let count = wb.chart_data(c.id).unwrap().series.len();
    assert!(count > 1);
    let mut f = ChartFormat::default();
    f.series.insert(count - 1, SeriesFormat { fill: text("#010203"), ..Default::default() });
    wb.update_chart(Chart { format: Some(f), ..c.clone() }).unwrap();
    let first = wb.chart_data(c.id).unwrap().series[0].values_ref.0 .1;
    wb.delete_columns(0, first, 1).unwrap();
    let data = wb.chart_data(c.id).unwrap();
    assert_eq!(data.series.len(), count - 1);
    assert_eq!(data.look.unwrap().series[count - 2].as_ref().unwrap().fill.as_deref(), Some("#010203"));
    wb.undo().unwrap();
    assert_eq!(wb.chart_data(c.id).unwrap().look.unwrap().series[count - 1].as_ref().unwrap().fill.as_deref(), Some("#010203"));
}

#[test]
fn a_reset_takes_the_formatting_of_a_file_away() {
    for file in ["xlsxwriter", "openpyxl"] {
        let mut wb = open(file);
        for c in all_charts(&wb) {
            wb.update_chart(Chart { format: Some(ChartFormat { reset: true, ..Default::default() }), ..c }).unwrap();
        }
        let back = reopened(&wb);
        for (c, b) in all_charts(&wb).iter().zip(all_charts(&back)) {
            // Cells, titles and what else is no formatting stay.
            assert_eq!((c.kind, &c.title, &c.range, c.legend, c.data_labels, &c.value_axis_title), (b.kind, &b.title, &b.range, b.legend, b.data_labels, &b.value_axis_title));
            assert!(wb.chart_data(c.id).unwrap().look.is_none(), "{file} {:?}", c.kind);
            let look = back.chart_data(b.id).unwrap().look.unwrap_or_default();
            // What is left is what CellX writes for every chart.
            let outside = ChartLook { series: Vec::new(), ..look };
            assert_eq!(outside, ChartLook::default(), "{file} {:?}", c.kind);
        }
    }
    // A chart of CellX's own has nothing to take away.
    let mut wb = own_charts();
    let c = wb.charts(0)[0].clone();
    wb.update_chart(Chart { format: Some(ChartFormat { reset: true, ..Default::default() }), ..c }).unwrap();
    assert!(wb.charts(0)[0].format.is_none());
}

/// Labels that say something else than the value are labels all the same.
#[test]
fn labels_of_a_file_are_read_with_what_they_say() {
    let mut wb = own_charts();
    let pie = wb.charts(0).into_iter().find(|c| c.kind == ChartKind::Pie).unwrap();
    let f = ChartFormat { labels: LabelFormat { value: Some(false), percent: Some(true), position: text("outEnd"), ..Default::default() }, ..Default::default() };
    wb.update_chart(Chart { data_labels: true, format: Some(f), ..pie.clone() }).unwrap();
    let mut back = reopened(&wb);
    let c = back.charts(0).into_iter().find(|c| c.kind == ChartKind::Pie).unwrap();
    let labels = |wb: &Workbook, id| wb.chart_data(id).unwrap().look.and_then(|l| l.series[0].as_ref()?.labels.clone());
    assert!(c.data_labels);
    let l = labels(&back, c.id).unwrap();
    assert_eq!((l.value, l.percent, l.position.as_deref()), (false, true, Some("outEnd")));
    back.update_chart(Chart { data_labels: false, ..c.clone() }).unwrap();
    assert!(labels(&back, c.id).is_none() && !written(&back, c.id).contains(r#"showPercent val="1""#));
}

#[test]
fn theme_colors_are_written_by_name() {
    let mut wb = own_charts();
    let c = wb.charts(0)[0].clone();
    let mut f = ChartFormat::default();
    f.series.insert(1, SeriesFormat { fill: text("accent5+40"), ..Default::default() });
    wb.update_chart(Chart { format: Some(f), ..c.clone() }).unwrap();
    let xml = written(&wb, c.id);
    assert!(xml.contains(r#"<a:schemeClr val="accent5"><a:lumMod val="60000"/><a:lumOff val="40000"/></a:schemeClr>"#), "{xml}");
    let data = wb.chart_data(c.id).unwrap();
    let theme = data.theme.clone();
    assert_eq!(theme.len(), THEME.len());
    let drawn = data.look.unwrap().series[1].clone().unwrap().fill.unwrap();
    assert!(drawn.starts_with('#') && drawn != theme[8]);
}

#[test]
fn wrong_values_are_refused() {
    let mut wb = own_charts();
    let c = wb.charts(0)[0].clone();
    let bad: [fn(&mut ChartFormat); 9] = [
        |f| f.value_axis = AxisFormat { min: to(5.0), max: to(5.0), ..Default::default() },
        |f| f.value_axis = AxisFormat { log: to(10.0), min: to(0.0), ..Default::default() },
        |f| f.value_axis.log = to(1.0),
        |f| f.value_axis.step = to(0.0),
        |f| f.value_axis.max = to(f64::NAN),
        |f| f.gap_width = to(501.0),
        |f| f.legend_position = Some("middle".into()),
        |f| f.value_axis.major_grid.color = text("red\"/>"),
        |f| {
            f.series.insert(0, SeriesFormat { symbol: text("heart"), ..Default::default() });
        },
    ];
    for (i, change) in bad.into_iter().enumerate() {
        let mut f = ChartFormat::default();
        change(&mut f);
        assert!(wb.update_chart(Chart { format: Some(f), ..c.clone() }).is_err(), "{i}");
    }
    assert!(wb.charts(0)[0].format.is_none());
}

#[test]
fn settings_as_the_app_sends_them() {
    let json = r##"{"series":{"0":{"fill":"accent1","width":2,"points":{"1":{"fill":"#FF0000"}}}},"value_axis":{"min":"Auto","max":10,"major_grid":{"show":false}},"gap_width":null}"##;
    let f: ChartFormat = serde_json::from_value(serde_json::from_str(json).unwrap()).unwrap();
    assert_eq!(f.series[&0].width, to(2.0));
    assert_eq!(f.series[&0].points[&1].fill, text("#FF0000"));
    assert_eq!((&f.value_axis.min, &f.value_axis.max), (&Some(Set::Auto), &to(10.0)));
    assert_eq!(serde_json::from_str::<ChartFormat>(&serde_json::to_string(&f).unwrap()).unwrap(), f);
}
