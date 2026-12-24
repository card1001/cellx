use std::collections::HashMap;
use std::io::Read;

use super::*;
use crate::extras::ChartGrouping;
use crate::workbook::{CellRange, Workbook};

const FILES: [(&str, &[u8]); 2] = [
    ("xlsxwriter", include_bytes!("../tests/fixtures/charts_xlsxwriter.xlsx")),
    ("openpyxl", include_bytes!("../tests/fixtures/charts_openpyxl.xlsx")),
];

/// The files above, and with `CELLX_CHART_IN=dir` those of a folder.
fn all_files() -> Vec<String> {
    let mut all: Vec<String> = FILES.iter().map(|f| f.0.to_string()).collect();
    if let Ok(dir) = std::env::var("CELLX_CHART_IN") {
        all.extend(std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path().display().to_string()));
    }
    all
}

pub(crate) fn open(name: &str) -> Workbook {
    let Some(bytes) = FILES.iter().find(|f| f.0 == name).map(|f| f.1) else {
        return Workbook::open_xlsx(std::path::Path::new(name)).unwrap();
    };
    let path = crate::project::new_work_dir().unwrap().join(format!("{name}.xlsx"));
    std::fs::write(&path, bytes).unwrap();
    Workbook::open_xlsx(&path).unwrap()
}

pub(crate) fn all_charts(wb: &Workbook) -> Vec<Chart> {
    (0..wb.sheet_names().len() as u32).flat_map(|s| wb.charts(s)).collect()
}

/// The text parts of a saved workbook.
pub(crate) fn saved(wb: &Workbook) -> HashMap<String, String> {
    let bytes = wb.xlsx_bytes().unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = HashMap::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let name = f.name().unwrap().to_string();
        let mut data = Vec::new();
        f.read_to_end(&mut data).unwrap();
        out.insert(name, String::from_utf8_lossy(&data).into_owned());
    }
    out
}

/// The chart part the file came with, for the `n`th chart CellX lists.
pub(crate) fn source(c: &Chart) -> String {
    c.original.as_ref().unwrap().file.xml.clone()
}

/// What is written for a chart: the part whose text is not another chart's.
pub(crate) fn written(wb: &Workbook, id: u32) -> String {
    let at = wb.charts.iter().position(|c| c.id == id).unwrap();
    let c = &wb.charts[at];
    // Charts are numbered sheet by sheet, in their order.
    let before = wb.charts.iter().enumerate().filter(|(i, o)| (o.sheet, *i) < (c.sheet, at)).count();
    saved(wb)[&format!("xl/charts/chart{}.xml", before + 1)].clone()
}

/// Element orders of the schema (ISO/IEC 29500-4, `dml-chart.xsd`), one type
/// a line: `Type child:Type:place:least:most …`.
pub(crate) fn check_schema(xml: &str) -> Result<(), String> {
    type Children = HashMap<&'static str, (&'static str, usize, bool, bool)>;
    let table: HashMap<&str, Children> = include_str!("../tests/fixtures/chart_schema.txt")
        .lines()
        .map(|l| {
            let mut words = l.split(' ');
            let name = words.next().unwrap();
            let children = words
                .map(|w| {
                    let p: Vec<&str> = w.split(':').collect();
                    (p[0], (p[1], p[2].parse().unwrap(), p[3] == "1", p[4] == "u" || p[0] == "ser"))
                })
                .collect();
            (name, children)
        })
        .collect();
    fn go(e: &El, kind: &str, table: &HashMap<&str, Children>, path: &str) -> Result<(), String> {
        let Some(children) = table.get(kind) else { return Ok(()) };
        let mut place = 0;
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for k in e.els().filter(|k| !k.is("AlternateContent")) {
            let here = format!("{path}/{}", k.local());
            let (kind, at, _, many) = children.get(k.local()).ok_or(format!("{here}: not allowed"))?;
            if *at < place {
                return Err(format!("{here}: out of order"));
            }
            place = *at;
            let n = seen.entry(k.local()).or_default();
            *n += 1;
            // Two axis ids, and two error bars of XY series.
            if *n > 1 && !many && !(k.is("axId") && *n <= 3) && !(k.is("errBars") && *n <= 2) {
                return Err(format!("{here}: more than one"));
            }
            go(k, kind, table, &here)?;
        }
        match children.iter().find(|(n, c)| c.2 && !seen.contains_key(*n)) {
            Some((n, _)) => Err(format!("{path}: {n} is missing")),
            None => Ok(()),
        }
    }
    let (_, root) = parse(xml).ok_or("not XML")?;
    go(&root, "CT_ChartSpace", &table, "")?;
    let plot = plot(&root).ok_or("no plot")?;
    let axes: Vec<String> = plot.els().filter(|a| is_axis(a)).filter_map(|a| a.child_val("axId")).collect();
    let used: Vec<String> = plot.els().filter(|g| g.local().ends_with("Chart")).flat_map(ax_ids).collect();
    if let Some(id) = used.iter().find(|i| !axes.contains(i)) {
        return Err(format!("axis {id} is missing"));
    }
    if let Some(id) = axes.iter().find(|i| !used.contains(i)) {
        return Err(format!("axis {id} is not used"));
    }
    for a in plot.els().filter(|a| is_axis(a)) {
        if !a.child_val("crossAx").is_some_and(|i| axes.contains(&i)) {
            return Err("an axis crosses none".into());
        }
    }
    for g in plot.els().filter(|g| g.local().ends_with("Chart")) {
        let (kind, three_d) = group_kind(g).ok_or("unknown type")?;
        let ok = label_places(kind, group_stacked(g), three_d);
        let mut bad = None;
        g.walk(&mut |e| {
            if e.is("dLblPos") && !ok.contains(&e.attr("val").unwrap().as_str()) {
                bad = e.attr("val");
            }
        });
        if let Some(b) = bad {
            return Err(format!("labels of {} at {b}", g.name));
        }
    }
    for what in ["idx", "order"] {
        let mut all: Vec<_> = plot.els().flat_map(|g| g.els()).filter(|s| s.is("ser")).map(|s| s.child_val(what)).collect();
        let n = all.len();
        all.sort();
        all.dedup();
        if all.len() != n {
            return Err(format!("series share c:{what}"));
        }
    }
    Ok(())
}

/// Leaves out the elements of a name, to compare the rest.
pub(crate) fn without(xml: &str, names: &[&str]) -> String {
    let (_, mut root) = parse(xml).unwrap();
    root.attrs.retain(|(n, _)| !n.starts_with("xmlns:"));
    for n in names {
        root.remove(n);
        root.walk_mut(&mut |e| e.remove(n));
    }
    text_of(&root)
}

type Change = (&'static str, fn(&mut Chart));

const CHANGES: [Change; 25] = [
    ("title", |c| c.title = "새 <제목> & \"글\"".into()),
    ("no-title", |c| c.title = String::new()),
    ("legend", |c| c.legend = !c.legend),
    ("labels", |c| c.data_labels = !c.data_labels),
    ("trendline", |c| c.trendline = !c.trendline),
    ("cat-title", |c| c.category_axis_title = "가로축".into()),
    ("val-title", |c| c.value_axis_title = if c.value_axis_title.is_empty() { "세로축".into() } else { String::new() }),
    ("hidden", |c| c.show_hidden = !c.show_hidden),
    ("stacked", |c| c.grouping = ChartGrouping::Stacked),
    ("percent", |c| c.grouping = ChartGrouping::Percent),
    ("clustered", |c| c.grouping = ChartGrouping::Clustered),
    ("secondary", |c| {
        if matches!(c.kind, ChartKind::Column | ChartKind::Line | ChartKind::Area) {
            c.secondary_axis_series = if c.secondary_axis_series.is_empty() { vec![1] } else { Vec::new() };
        }
    }),
    ("secondary-bounds", |c| {
        c.secondary_axis_min = Some(0.0);
        c.secondary_axis_max = Some(5.0);
    }),
    ("combo", |c| {
        if matches!(c.kind, ChartKind::Column | ChartKind::Line | ChartKind::Area) {
            c.series_kinds = vec![None, Some(if c.kind == ChartKind::Line { ChartKind::Area } else { ChartKind::Line })];
        }
    }),
    ("column", |c| set_kind(c, ChartKind::Column)),
    ("bar", |c| set_kind(c, ChartKind::Bar)),
    ("line", |c| set_kind(c, ChartKind::Line)),
    ("area", |c| set_kind(c, ChartKind::Area)),
    ("pie", |c| set_kind(c, ChartKind::Pie)),
    ("doughnut", |c| set_kind(c, ChartKind::Doughnut)),
    ("scatter", |c| set_kind(c, ChartKind::Scatter)),
    ("bubble", |c| set_kind(c, ChartKind::Bubble)),
    ("radar", |c| set_kind(c, ChartKind::Radar)),
    ("histogram", |c| set_kind(c, ChartKind::Histogram)),
    ("funnel", |c| set_kind(c, ChartKind::Funnel)),
];

fn set_kind(c: &mut Chart, kind: ChartKind) {
    c.kind = kind;
    c.series_kinds.clear();
    c.secondary_axis_series.clear();
    c.error_bars.clear();
}

/// `CELLX_CHART_OUT=dir` keeps the files, to open them in other programs.
pub(crate) fn keep_file(wb: &Workbook, name: &str) {
    if let Ok(dir) = std::env::var("CELLX_CHART_OUT") {
        std::fs::write(std::path::Path::new(&dir).join(format!("{name}.xlsx")), wb.xlsx_bytes().unwrap()).unwrap();
        // What the app draws, to compare with it.
        let drawn: Vec<_> = all_charts(wb).into_iter().map(|c| serde_json::json!({ "data": wb.chart_data(c.id).unwrap(), "chart": c })).collect();
        std::fs::write(std::path::Path::new(&dir).join(format!("{name}.json")), serde_json::to_string(&drawn).unwrap()).unwrap();
    }
}

#[test]
fn every_change_of_every_chart_is_valid_and_read_back() {
    let mut failed = Vec::new();
    for file in all_files() {
        let file = file.as_str();
        for (name, change) in CHANGES {
            let mut wb = open(file);
            let before = all_charts(&wb);
            for c in &before {
                let mut n = c.clone();
                change(&mut n);
                n.secondary_axis_series.retain(|_| !matches!(n.kind, ChartKind::Pie));
                if let Err(e) = wb.update_chart(n) {
                    // A chart with one series has no second one to change.
                    assert!(matches!(name, "secondary" | "combo"), "{file} {name}: {e}");
                }
            }
            keep_file(&wb, &format!("{}-{name}", file.replace(['/', '.'], "_")));
            let after = all_charts(&wb);
            let mut fresh = Workbook::new().unwrap();
            let bytes = wb.xlsx_bytes().unwrap();
            let path = crate::project::new_work_dir().unwrap().join("back.xlsx");
            std::fs::write(&path, &bytes).unwrap();
            std::mem::swap(&mut fresh, &mut Workbook::open_xlsx(&path).unwrap());
            let back = all_charts(&fresh);
            assert_eq!(back.len(), after.len(), "{file} {name}");
            for ((c, was), b) in after.iter().zip(&before).zip(&back) {
                let at = format!("{file} {name} chart {} ({:?})", c.id, was.kind);
                let xml = written(&wb, c.id);
                // Files of a folder may break the schema themselves, as those of LibreOffice do.
                let valid = check_schema(&source(was));
                if FILES.iter().any(|f| f.0 == file) {
                    assert_eq!(valid, Ok(()), "{at}");
                }
                if let (Ok(()), Err(e)) = (valid, check_schema(&xml)) {
                    failed.push(format!("{at}: {e}"));
                }
                // The part of the file was changed, not replaced by CellX's own.
                let root = |x: &str| parse(x).unwrap().1.name;
                assert_eq!(root(&xml), root(&source(was)), "{at}");
                let see = |c: &Chart| {
                    let axes = has_axes(c.kind) && c.kind != ChartKind::Radar && !c.kind.derived();
                    format!(
                        "{:?} {} {} {:?} {:?} {:?} {} {:?}",
                        c.kind, c.legend, c.show_hidden,
                        if c.kind.stackable() { c.grouping } else { ChartGrouping::Clustered },
                        c.series_kinds.iter().rposition(|k| k.is_some()).map(|i| &c.series_kinds[..=i]),
                        c.secondary_axis_series,
                        // Labels of one series out of two are on for all when the other became its sizes.
                        c.data_labels || c.kind == ChartKind::Bubble,
                        axes.then_some((&c.category_axis_title, &c.value_axis_title))
                    )
                };
                if see(c) != see(b) {
                    failed.push(format!("{at}: {} read as {}", see(c), see(b)));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn a_change_touches_only_its_own_elements() {
    let cases: [(&str, &[&str]); 7] = [
        ("title", &["title", "autoTitleDeleted"]),
        ("no-title", &["title", "autoTitleDeleted"]),
        ("legend", &["legend"]),
        ("labels", &["dLbls"]),
        ("trendline", &["trendline"]),
        ("cat-title", &["title"]),
        ("hidden", &["plotVisOnly"]),
    ];
    for (file, _) in FILES {
        for (name, touched) in cases {
            let change = CHANGES.iter().find(|c| c.0 == name).unwrap().1;
            let mut wb = open(file);
            for c in all_charts(&wb) {
                let mut n = c.clone();
                change(&mut n);
                wb.update_chart(n).unwrap();
            }
            for c in all_charts(&wb) {
                let (old, new) = (source(&c), written(&wb, c.id));
                assert_eq!(without(&old, touched), without(&new, touched), "{file} {name} {:?}", c.kind);
            }
        }
    }
}

#[test]
fn defaults_of_office_2007_files_are_written_out() {
    let wb = open("xlsxwriter");
    let c = wb.charts(0)[0].clone();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(FILES[0].1)).unwrap();
    let mut xml = String::new();
    zip.by_name("xl/charts/chart1.xml").unwrap().read_to_string(&mut xml).unwrap();
    assert!(!xml.contains("showCatName") && !xml.contains("dispRSqr"));
    let new = written(&wb, c.id);
    check_schema(&new).unwrap();
    assert!(new.contains(r#"<c:showCatName val="0"/>"#) && new.contains(r#"<c:dispRSqr val="0"/>"#));
    // Nothing else is different.
    let added = ["showLegendKey", "showCatName", "showSerName", "showPercent", "showBubbleSize", "dispRSqr", "dispEq", "majorTickMark", "minorTickMark"];
    assert_eq!(without(&xml, &added), without(&new, &added));
    // Files of other versions stay to the letter.
    let line = open("openpyxl").charts(0)[0].clone();
    let other = open("openpyxl");
    assert_eq!(written(&other, line.id), source(&line));
}

#[test]
fn titles_keep_their_font_and_new_series_look_like_the_others() {
    let mut wb = open("xlsxwriter");
    let first = wb.charts(0)[0].clone();
    assert_eq!((first.title.as_str(), first.kind), ("분기 실적", ChartKind::Column));
    let mut c = first.clone();
    c.title = "바뀐 제목".into();
    c.value_axis_title = "원화".into();
    c.range = "A1:D5".into();
    wb.update_chart(c).unwrap();
    let xml = written(&wb, first.id);
    check_schema(&xml).unwrap();
    let (_, root) = parse(&xml).unwrap();
    let title = root.at(&["chart", "title"]).unwrap();
    assert_eq!(title.child_val("overlay").as_deref(), Some("1"));
    let run = title.at(&["tx", "rich", "p", "r"]).unwrap();
    assert_eq!(run.child("t").unwrap().text(), "바뀐 제목");
    let rpr = text_of(run.child("rPr").unwrap());
    assert!(rpr.contains("Georgia") && rpr.contains("7030A0") && rpr.contains("sz=\"1300\""), "{rpr}");
    let plot = plot(&root).unwrap();
    let sers: Vec<&El> = plot.child("barChart").unwrap().els().filter(|s| s.is("ser")).collect();
    assert_eq!(sers.len(), 3);
    let one = text_of(sers[0]);
    for kept in ["C00000", "00B050", "0070C0", "FF00FF", "00FF00", "uniqueId", "#,##0.0"] {
        assert!(one.contains(kept), "{kept} is gone: {one}");
    }
    let two = text_of(sers[1]);
    assert!(two.contains("pattFill") && two.contains("wdUpDiag"));
    // The new series: its own cells and number, no id of another.
    let three = text_of(sers[2]);
    assert!(three.contains("<c:f>Data!$D$2:$D$5</c:f>") && three.contains("<c:v>0.33</c:v>") && !three.contains("uniqueId"), "{three}");
    assert_eq!(sers[2].child_val("idx").as_deref(), Some("2"));
    // What the chart does not know about.
    for kept in ["c14:style", "minorGridlines", "FFFFCC", "F2F2F2", "<c:majorUnit val=\"30\"/>", "<c:gapWidth val=\"80\"/>", "userShapes", "prst=\"dash\"".trim_start_matches("prst=")] {
        assert!(xml.contains(kept), "{kept} is gone");
    }
}

#[test]
fn a_longer_range_moves_the_references_and_fills_the_caches() {
    let mut wb = open("openpyxl");
    wb.set_inputs(0, &[(10, 1, "2026-09-01".into()), (10, 2, "27".into()), (10, 3, "22".into()), (10, 4, "81".into())]).unwrap();
    for c in wb.charts(0) {
        let mut n = c.clone();
        n.range = c.range.replace('9', "10");
        assert_ne!(n.range, c.range);
        wb.update_chart(n).unwrap();
        let xml = written(&wb, c.id);
        check_schema(&xml).unwrap();
        let old = source(&c);
        // The caches of the old part are empty (openpyxl writes none).
        assert_eq!(without(&old, &["f", "numCache", "strCache"]), without(&xml, &["f", "numCache", "strCache"]));
        assert!(!xml.contains("$9<") && xml.contains("$10<"), "{xml}");
        assert!(xml.contains("<v>27</v>") || xml.contains("<v>81</v>"), "{xml}");
    }
    // Dates are categories, as the file says, and not a series; a column left
    // out of the chart stays left out, also on screen.
    let line = wb.charts(0).into_iter().find(|c| c.kind == ChartKind::Line).unwrap();
    let data = wb.chart_data(line.id).unwrap();
    assert_eq!(data.series.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["A", "B", "C"]);
    assert_eq!((data.categories.len(), data.series[2].values[8]), (9, Some(81.0)));
    let area = wb.charts(0).into_iter().find(|c| c.kind == ChartKind::Area).unwrap();
    assert_eq!(wb.chart_data(area.id).unwrap().series.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["A", "C"]);
    // One more column: the dates stay categories.
    let bar = wb.charts(0).into_iter().find(|c| c.kind == ChartKind::Bar).unwrap();
    let mut n = bar.clone();
    n.range = "A1:D10".into();
    wb.update_chart(n).unwrap();
    assert_eq!(wb.chart_data(bar.id).unwrap().series.len(), 3);
    let xml = written(&wb, bar.id);
    check_schema(&xml).unwrap();
    assert!(xml.contains("333399") && xml.contains("$D$2:$D$10") && xml.matches("$A$2:$A$10").count() == 3, "{xml}");
    wb.undo().unwrap();
    let area = wb.charts(0).into_iter().find(|c| c.kind == ChartKind::Area).unwrap();
    let xml = written(&wb, area.id);
    assert!(xml.contains("$B$2:$B$10") && xml.contains("$D$2:$D$10") && !xml.contains("$C$"));
}

#[test]
fn moved_cells_renames_copies_undo_and_projects_keep_the_formatting() {
    let refs = ["f", "numCache", "strCache"];
    let mut wb = open("xlsxwriter");
    let ids: Vec<u32> = wb.charts(0).iter().map(|c| c.id).collect();
    // Moving and resizing leave the part as it is.
    let mut c = wb.charts(0)[0].clone();
    c.anchor.row += 2;
    c.anchor.width += 50.0;
    wb.update_chart(c).unwrap();
    for c in all_charts(&wb) {
        assert_eq!(written(&wb, c.id), source(&c));
    }
    // Rows above the data and inside it.
    wb.insert_rows(0, 1, 2).unwrap();
    wb.insert_rows(0, 5, 1).unwrap();
    wb.rename_sheet(0, "새 데이터").unwrap();
    for id in &ids {
        let c = wb.charts(0).into_iter().find(|c| c.id == *id).unwrap();
        let (old, new) = (source(&c), written(&wb, *id));
        check_schema(&new).unwrap();
        assert_eq!(without(&old, &refs), without(&new, &refs));
        assert!(new.contains("'새 데이터'!$B$4:$B$8") && !new.contains("Data!"), "{new}");
        assert!(new.contains("<c:ptCount val=\"5\"/>"));
    }
    // A copy of the sheet shows its own cells.
    let copy = wb.copy_sheet(0, 1).unwrap();
    let c = wb.charts(copy)[0].clone();
    let new = written(&wb, c.id);
    assert_eq!(without(&source(&c), &refs), without(&new, &refs));
    assert!(new.contains("'새 데이터 (2)'!$B$4:$B$8") && !new.contains("'새 데이터'!"), "{new}");
    // Deleting the column of a series takes the series away, not the formatting.
    wb.delete_columns(copy, 2, 1).unwrap();
    let new = written(&wb, c.id);
    check_schema(&new).unwrap();
    assert!(new.contains("wdUpDiag") && !new.contains("C00000") && !new.contains("#REF!"), "{new}");
    wb.undo().unwrap();
    assert!(written(&wb, c.id).contains("C00000"));

    // Its settings do not pass to the series after it.
    let combo = wb.charts(copy)[1].clone();
    assert_eq!(combo.secondary_axis_series, [1]);
    wb.delete_columns(copy, 2, 1).unwrap();
    let left = wb.charts(copy)[1].clone();
    assert_eq!((left.secondary_axis_series.as_slice(), left.series_kinds.as_slice()), (&[0usize][..], &[Some(ChartKind::Line)][..]));
    assert!(written(&wb, left.id).contains("dashDot".trim_end_matches("Dot")));
    wb.undo().unwrap();

    // Undo brings back the part of the file.
    let mut t = c.clone();
    let before = written(&wb, c.id);
    set_kind(&mut t, ChartKind::Pie);
    wb.update_chart(t).unwrap();
    assert!(written(&wb, c.id).contains("pieChart"));
    wb.undo().unwrap();
    assert_eq!(written(&wb, c.id), before);

    // A project keeps it, with the parts it refers to.
    let mut t = c.clone();
    t.title = "프로젝트".into();
    wb.update_chart(t).unwrap();
    let file = crate::project::new_work_dir().unwrap().join("p.cellx");
    crate::project::save_project(&mut wb, &file).unwrap();
    let mut back = crate::project::open_project(&file).unwrap();
    let c = back.charts(copy)[0].clone();
    assert_eq!(c.title, "프로젝트");
    let mut t = c.clone();
    t.legend = false;
    back.update_chart(t).unwrap();
    let xml = written(&back, c.id);
    assert!(xml.contains("Georgia") && xml.contains("wdUpDiag") && xml.contains("프로젝트"));
    let parts = saved(&back);
    let rels: Vec<&String> = parts.iter().filter(|(n, x)| n.starts_with("xl/charts/_rels/chart") && x.contains("chartUserShapes")).map(|(_, x)| x).collect();
    assert_eq!(rels.len(), 2, "the chart and its copy");
    for r in rels {
        for t in r.split("Target=\"").skip(1).map(|t| t.split('"').next().unwrap()) {
            assert!(parts.contains_key(&format!("xl/charts/{t}")), "{t}");
            assert!(parts["[Content_Types].xml"].contains(&format!("/xl/charts/{t}\"")), "{t}");
            if t.ends_with("drawing9.xml") {
                // The picture inside the shapes of the chart.
                let inner = &parts[&format!("xl/charts/_rels/{t}.rels")];
                let logo = inner.split("Target=\"").nth(1).unwrap().split('"').next().unwrap();
                assert!(parts.contains_key(&format!("xl/charts/{logo}")));
            }
        }
    }
    assert!(parts.iter().any(|(n, x)| n.starts_with("xl/drawings/drawing") && x.contains("descr=\"분기 실적 그림\"")));
}

#[test]
fn a_change_of_type_keeps_colors_and_fonts() {
    let mut wb = open("xlsxwriter");
    let first = wb.charts(0)[0].clone();
    let with = |wb: &mut Workbook, kind| {
        let mut c = first.clone();
        set_kind(&mut c, kind);
        wb.update_chart(c).unwrap();
        written(wb, first.id)
    };
    let line = with(&mut wb, ChartKind::Line);
    let (_, root) = parse(&line).unwrap();
    let ser = plot(&root).unwrap().at(&["lineChart", "ser"]).unwrap();
    assert_eq!(ser.at(&["spPr", "ln", "solidFill", "srgbClr"]).unwrap().attr("val").as_deref(), Some("C00000"));
    assert!(ser.at(&["spPr", "solidFill"]).is_none() && ser.child("dPt").is_none() && ser.child("trendline").is_some());
    for kept in ["Georgia", "FFFFCC", "minorGridlines", "c14:style", "#,##0\"원\"".replace('"', "&quot;").as_str()] {
        assert!(line.contains(kept), "{kept} is gone");
    }
    let bar = with(&mut wb, ChartKind::Bar);
    let (_, root) = parse(&bar).unwrap();
    let p = plot(&root).unwrap();
    assert_eq!(p.child_val("catAx"), None);
    assert_eq!(p.child("catAx").unwrap().child_val("axPos").as_deref(), Some("l"));
    assert_eq!(p.child("valAx").unwrap().child_val("axPos").as_deref(), Some("b"));
    assert!(bar.contains("wdUpDiag") && bar.contains("00B050") && bar.contains("<c:gapWidth val=\"80\"/>"));
    let pie = with(&mut wb, ChartKind::Pie);
    assert!(pie.contains("Georgia") && pie.contains("F2F2F2") && pie.contains("00B050") && !pie.contains("catAx"));
    let histogram = with(&mut wb, ChartKind::Histogram);
    assert!(histogram.contains("Georgia") && histogram.contains("F2F2F2") && histogram.contains("cellx:source") && histogram.contains("C00000"));
    // Back to the type of the file: its part again, to the letter.
    wb.update_chart(first.clone()).unwrap();
    assert_eq!(written(&wb, first.id), source(&first));
}

#[test]
fn colors_scales_and_cell_titles_are_drawn() {
    let mut wb = open("xlsxwriter");
    let charts = wb.charts(0);
    let look = wb.chart_data(charts[0].id).unwrap().look.unwrap();
    let s = look.series[0].clone().unwrap();
    assert_eq!((s.fill.as_deref(), s.line.as_deref(), s.line_width), (Some("#C00000"), Some("#000000"), Some(2.0)));
    assert_eq!(s.points[&1].fill.as_deref(), Some("#00B050"));
    assert_eq!((look.value_axis.min, look.value_axis.max, look.value_axis.step), (Some(20.0), Some(200.0), Some(30.0)));
    assert_eq!(look.value_axis.format.as_deref(), Some("#,##0\"원\""));
    // The scale of a file means nothing on a 100% axis.
    let mut c = charts[0].clone();
    c.grouping = ChartGrouping::Percent;
    wb.update_chart(c).unwrap();
    let axis = wb.chart_data(charts[0].id).unwrap().look.unwrap().value_axis;
    assert_eq!((axis.min, axis.max, axis.step, axis.format), (None, None, None, None));
    // Its gridlines are the same as before.
    assert_eq!(axis.major_grid, look.value_axis.major_grid);
    assert!(!written(&wb, charts[0].id).contains("majorUnit"));
    // The title of a cell follows the cell until the user types one.
    let linked = &charts[1];
    assert_eq!(wb.chart_data(linked.id).unwrap().title, "매출");
    wb.set_inputs(0, &[(1, 2, "판매".into())]).unwrap();
    assert_eq!(wb.chart_data(linked.id).unwrap().title, "판매");
    let look = wb.chart_data(linked.id).unwrap().look.unwrap();
    assert_eq!(look.series[1].as_ref().unwrap().line.as_deref(), Some("#ED7D31"));
    let mut c = linked.clone();
    c.title = "직접".into();
    wb.update_chart(c).unwrap();
    assert_eq!(wb.chart_data(linked.id).unwrap().title, "직접");
    assert!(written(&wb, linked.id).contains("Georgia"));
    // A chart CellX made has none.
    let own = wb.add_chart(0, ChartKind::Column, CellRange { r0: 1, c0: 1, r1: 5, c1: 2 }).unwrap();
    assert!(wb.chart_data(own.id).unwrap().look.is_none());
}

#[test]
fn colors_follow_the_theme_and_its_shades() {
    let theme = ironcalc_base::types::Theme::default();
    let c = |x: &str| color(&parse(x).unwrap().1, &theme);
    let accent = theme.accent1.to_uppercase();
    assert_eq!(c(r#"<a:schemeClr val="accent1"/>"#).unwrap().trim_start_matches('#'), accent.trim_start_matches('#'));
    assert_eq!(c(r#"<a:srgbClr val="FF0000"><a:lumMod val="50000"/></a:srgbClr>"#).as_deref(), Some("#800000"));
    assert_eq!(c(r#"<a:srgbClr val="000000"><a:lumMod val="65000"/><a:lumOff val="35000"/></a:srgbClr>"#).as_deref(), Some("#595959"));
    assert_eq!(c(r#"<a:hslClr hue="0" sat="0" lum="0"/>"#), None);
}

#[test]
fn sheet_names_are_replaced_however_they_are_quoted() {
    let r = |t: &str| rename_sheet(t, "It's", "New!");
    assert_eq!(r("'It''s'!$A$1:$A$3"), "New!$A$1:$A$3");
    assert_eq!(r("('It''s'!$A$1,'It''s'!$C$1)"), "(New!$A$1,New!$C$1)");
    assert_eq!(rename_sheet("Data!A1", "data", "D!"), "D!A1");
    assert_eq!(rename_sheet("MyData!A1", "Data", "D!"), "MyData!A1");
}
