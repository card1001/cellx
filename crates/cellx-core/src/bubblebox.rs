//! Bubble and box-and-whisker charts.
//!
//! A bubble chart is Excel's own `c:bubbleChart` (written by `ooxml`). Excel's
//! box plot is a `cx:chart` part, so, like the histogram (see `chartkinds`), it
//! is saved as an ordinary chart that looks the same: the boxes are stacked
//! columns on an invisible base, the whiskers are error bars and the means and
//! outliers are markers of line series without lines.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::chartkinds::{name_xml, num_lit, str_lit, AXES, SHOW};
use crate::extras::{ChartData, Series};
use crate::ooxml::ChartXml;

/// More series or boxes than these cannot be told apart on a chart (and Excel
/// stops at 255 series, of which each series of boxes takes seven).
pub const MAX_BOX_SERIES: usize = 20;
pub const MAX_BOXES: usize = 200;
/// Outliers drawn for one box; the rest are thinned out evenly.
pub const MAX_OUTLIERS: usize = 100;
/// Outlier series written to xlsx.
const MAX_OUTLIER_SERIES: usize = 50;

/// What one box draws.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct BoxStats {
    pub q1: f64,
    pub median: f64,
    pub q3: f64,
    pub mean: f64,
    /// Ends of the whiskers: the last values within 1.5 IQR of the box.
    pub low: f64,
    pub high: f64,
    /// Values beyond the whiskers, ascending.
    pub outliers: Vec<f64>,
}

/// QUARTILE.EXC or QUARTILE.INC of sorted values. The exclusive method has no
/// quartile outside `1/(n+1)..n/(n+1)`; the nearest value stands in there.
fn quantile(sorted: &[f64], p: f64, inclusive: bool) -> f64 {
    let n = sorted.len();
    let h = if inclusive { (n - 1) as f64 * p } else { (n + 1) as f64 * p - 1.0 };
    let h = h.clamp(0.0, (n - 1) as f64);
    let i = h.floor() as usize;
    let next = sorted[(i + 1).min(n - 1)];
    sorted[i] + (h - i as f64) * (next - sorted[i])
}

/// Statistics of one box; `None` without values. `values` is sorted in place.
pub fn box_stats(values: &mut [f64], inclusive: bool) -> Option<BoxStats> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable_by(f64::total_cmp);
    let [q1, median, q3] = [0.25, 0.5, 0.75].map(|p| quantile(values, p, inclusive));
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let (lo, hi) = (q1 - 1.5 * (q3 - q1), q3 + 1.5 * (q3 - q1));
    let start = values.partition_point(|v| *v < lo);
    let end = values.partition_point(|v| *v <= hi);
    // A whisker never ends inside the box.
    let low = values.get(start).map_or(q1, |v| v.min(q1));
    let high = values[..end].last().map_or(q3, |v| v.max(q3));
    let beyond: Vec<f64> = values[..start].iter().chain(&values[end..]).copied().collect();
    let outliers = if beyond.len() > MAX_OUTLIERS {
        (0..MAX_OUTLIERS).map(|i| beyond[i * (beyond.len() - 1) / (MAX_OUTLIERS - 1)]).collect()
    } else {
        beyond
    };
    Some(BoxStats { q1, median, q3, mean, low, high, outliers })
}

/// Groups the values of every visible series by their category (one group
/// without a category column) and works out the boxes.
pub(crate) fn derive_boxes(mut data: ChartData, inclusive: bool) -> ChartData {
    let hidden_series: HashSet<usize> = data.hidden_series.drain(..).collect();
    let hidden: HashSet<usize> = data.hidden_points.drain(..).collect();
    data.series = std::mem::take(&mut data.series)
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !hidden_series.contains(i))
        .map(|(_, s)| s)
        .take(MAX_BOX_SERIES)
        .collect();
    let grouped = data.categories_ref.is_some();
    let limit = MAX_BOXES / data.series.len().max(1);
    let mut groups: Vec<String> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    let points = data.series.first().map_or(0, |s| s.values.len());
    let group_of: Vec<Option<usize>> = (0..points)
        .map(|i| {
            if hidden.contains(&i) {
                return None;
            }
            let name = if grouped { data.categories.get(i).map_or("", String::as_str) } else { "" };
            if let Some(g) = index.get(name) {
                return Some(*g);
            }
            if groups.len() >= limit {
                return None;
            }
            index.insert(name, groups.len());
            groups.push(name.to_string());
            Some(groups.len() - 1)
        })
        .collect();
    let boxes: Vec<Vec<Option<BoxStats>>> = data
        .series
        .iter()
        .map(|s| {
            let mut values = vec![Vec::new(); groups.len()];
            for (v, g) in s.values.iter().zip(&group_of) {
                if let (Some(v), Some(g)) = (v.filter(|v| v.is_finite()), g) {
                    values[*g].push(v);
                }
            }
            values.iter_mut().map(|v| box_stats(v, inclusive)).collect()
        })
        .collect();
    for (s, b) in data.series.iter_mut().zip(&boxes) {
        s.values = b.iter().map(|b| b.as_ref().map(|b| b.median)).collect();
    }
    data.categories = groups;
    data.categories_ref = None;
    data.boxes = Some(boxes);
    data
}

/// The value axis of the boxes: round bounds, from zero only when the values
/// are not far from it (as Excel chooses the minimum of an axis).
pub fn axis_bounds(min: f64, max: f64) -> (f64, f64) {
    let (mut lo, mut hi) = (min, max);
    if lo > 0.0 && lo < hi * 5.0 / 6.0 {
        lo = 0.0;
    }
    if hi < 0.0 && hi > lo * 5.0 / 6.0 {
        hi = 0.0;
    }
    if lo >= hi {
        (lo, hi) = (lo.min(0.0), hi.max(0.0));
    }
    if lo == hi {
        hi = lo + 1.0;
    }
    let raw = (hi - lo) / 5.0;
    let mag = 10f64.powf(raw.log10().floor());
    let norm = raw / mag;
    let step = mag * if norm <= 1.0 { 1.0 } else if norm <= 2.0 { 2.0 } else if norm <= 2.5 { 2.5 } else if norm <= 5.0 { 5.0 } else { 10.0 };
    ((lo / step).floor() * step, (hi / step).ceil() * step)
}

const NO_LINE: &str = r#"<c:spPr><a:ln><a:noFill/></a:ln></c:spPr>"#;

fn solid(color: &str) -> String {
    format!(r#"<c:spPr><a:solidFill><a:srgbClr val="{color}"/></a:solidFill><a:ln><a:noFill/></a:ln></c:spPr>"#)
}

fn literal(tx: &str) -> String {
    format!("<c:tx><c:v>{tx}</c:v></c:tx>")
}

fn marker(symbol: &str, size: u8, color: &str) -> String {
    format!(r#"<c:marker><c:symbol val="{symbol}"/><c:size val="{size}"/><c:spPr><a:noFill/><a:ln w="9525"><a:solidFill><a:srgbClr val="{color}"/></a:solidFill></a:ln></c:spPr></c:marker>"#)
}

/// One whisker of every box, as custom error bars on points at the box's end.
fn whiskers(kind: &str, lengths: &[Option<f64>]) -> String {
    let values = num_lit(lengths);
    // `num_lit` writes a `c:val`; an error bar holds the same literal.
    let lit = values.trim_start_matches("<c:val>").trim_end_matches("</c:val>");
    format!(r#"<c:errBars><c:errBarType val="{kind}"/><c:errValType val="cust"/><c:noEndCap val="0"/><c:{kind}>{lit}</c:{kind}><c:spPr><a:ln w="9525"><a:solidFill><a:srgbClr val="404040"/></a:solidFill></a:ln></c:spPr></c:errBars>"#)
}

/// The plot of a box chart, the legend entries to leave out and the bounds of
/// the value axis.
pub(crate) fn box_xml(ch: &ChartXml, data_labels: bool) -> (String, Vec<usize>, Option<(f64, f64)>) {
    const PALETTE: [&str; 6] = ["4472C4", "ED7D31", "A5A5A5", "FFC000", "5B9BD5", "70AD47"];
    let d = &ch.data;
    let boxes: &[Vec<Option<BoxStats>>] = d.boxes.as_deref().unwrap_or_default();
    let (ns, ng) = (boxes.len(), d.categories.len());
    let all = || boxes.iter().flatten().flatten();
    if all().next().is_none() {
        // A chart without numbers still needs a point to be a valid series.
        let plot = format!(
            r#"<c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:varyColors val="0"/><c:ser><c:idx val="0"/><c:order val="0"/>{}<c:invertIfNegative val="0"/>{}{}</c:ser>{AXES}</c:barChart>"#,
            name_xml(ch, d.series.first()),
            str_lit(&[" ".to_string()]),
            num_lit(&[Some(0.0)])
        );
        return (plot, Vec::new(), None);
    }
    let min = all().map(|b| b.outliers.first().map_or(b.low, |v| v.min(b.low))).fold(f64::INFINITY, f64::min);
    let max = all().map(|b| b.outliers.last().map_or(b.high, |v| v.max(b.high))).fold(f64::NEG_INFINITY, f64::max);
    let bounds = axis_bounds(min, max);
    // Half the thickness of the median line.
    let half = (bounds.1 - bounds.0) * 0.004;

    // A place on the category axis for every box, a gap between groups.
    let stride = ns + usize::from(ns > 1 && ng > 1);
    let slots = ng * stride - (stride - ns);
    let mut cats = vec![" ".to_string(); slots];
    for (g, name) in d.categories.iter().enumerate() {
        if ng == 1 && name.is_empty() {
            for (s, series) in d.series.iter().enumerate() {
                cats[s] = series.name.clone();
            }
        } else {
            cats[g * stride + ns / 2] = name.clone();
        }
    }
    let cats = str_lit(&cats);
    let at = |s: usize, value: &dyn Fn(&BoxStats) -> Option<f64>| -> Vec<Option<f64>> {
        let mut out = vec![None; slots];
        for (g, b) in boxes[s].iter().enumerate() {
            out[g * stride + s] = b.as_ref().and_then(value);
        }
        out
    };
    let every = |value: &dyn Fn(&BoxStats) -> Option<f64>| -> Vec<Option<f64>> {
        let mut out = vec![None; slots];
        for (s, series) in boxes.iter().enumerate() {
            for (g, b) in series.iter().enumerate() {
                out[g * stride + s] = b.as_ref().and_then(value);
            }
        }
        out
    };

    // The box as the bands below, at and above the median.
    let band = |b: &BoxStats, i: usize| -> (f64, f64) {
        let (m0, m1) = (b.median - half, b.median + half);
        [(b.q1.min(m0), m0), (m0, m1), (m1, b.q3.max(m1))][i]
    };
    let mut bars = String::new();
    let mut unlisted = Vec::new();
    let mut count = 0;
    for (s, series) in d.series.iter().enumerate() {
        let color = PALETTE[s % PALETTE.len()];
        // The base, the bands from zero up, and the bands from zero down, in
        // the order they stack away from zero.
        let base = at(s, &|b| {
            let (lo, hi) = (band(b, 0).0, band(b, 2).1);
            if lo > 0.0 { Some(lo) } else if hi < 0.0 { Some(hi) } else { None }
        });
        let parts = [(None, true), (Some(0), true), (Some(1), true), (Some(2), true), (Some(2), false), (Some(1), false), (Some(0), false)];
        for (part, up) in parts {
            let values = match part {
                None => base.clone(),
                Some(i) => at(s, &|b| {
                    let (lo, hi) = band(b, i);
                    match (up, lo >= 0.0, hi <= 0.0) {
                        (true, true, _) => Some(hi - lo),
                        (true, false, false) => Some(hi),
                        (false, _, true) => Some(lo - hi),
                        (false, false, false) => Some(lo),
                        _ => None,
                    }
                }),
            };
            // The lower band stands for the series in the legend.
            let listed = part == Some(0) && up;
            if !listed {
                unlisted.push(count);
            }
            let tx = if listed { name_xml(ch, Some(series)) } else { literal(" ") };
            let sppr = match part {
                None => r#"<c:spPr><a:noFill/><a:ln><a:noFill/></a:ln></c:spPr>"#.to_string(),
                Some(1) => solid("262626"),
                Some(_) => solid(color),
            };
            bars.push_str(&format!(
                r#"<c:ser><c:idx val="{count}"/><c:order val="{count}"/>{tx}{sppr}<c:invertIfNegative val="0"/>{cats}{}</c:ser>"#,
                num_lit(&values)
            ));
            count += 1;
        }
    }

    let labels = if data_labels { format!(r#"<c:dLbls><c:dLblPos val="r"/>{SHOW}</c:dLbls>"#) } else { String::new() };
    let mut lines = String::new();
    let mut line = |tx: &str, marker: &str, labels: &str, bars: &str, values: &[Option<f64>]| {
        unlisted.push(count);
        lines.push_str(&format!(
            r#"<c:ser><c:idx val="{count}"/><c:order val="{count}"/>{}{NO_LINE}{marker}{labels}{bars}{cats}{}<c:smooth val="0"/></c:ser>"#,
            literal(tx),
            num_lit(values)
        ));
        count += 1;
    };
    let none = r#"<c:marker><c:symbol val="none"/></c:marker>"#;
    line("위 수염", none, "", &whiskers("plus", &every(&|b| Some(b.high - b.q3))), &every(&|b| Some(b.q3)));
    line("아래 수염", none, "", &whiskers("minus", &every(&|b| Some(b.q1 - b.low))), &every(&|b| Some(b.q1)));
    line("평균", &marker("x", 7, "262626"), &labels, "", &every(&|b| Some(b.mean)));
    let most = all().map(|b| b.outliers.len()).max().unwrap_or(0);
    let drawn = most.min(MAX_OUTLIER_SERIES);
    let color = if ns == 1 { PALETTE[0] } else { "595959" };
    for k in 0..drawn {
        // Thinned evenly, keeping the farthest ones.
        let pick = |b: &BoxStats| {
            let n = b.outliers.len();
            let i = if n <= drawn { k } else { k * (n - 1) / (drawn - 1).max(1) };
            b.outliers.get(i).copied()
        };
        line("이상값", &marker("circle", 5, color), &labels, "", &every(&pick));
    }
    let plot = format!(
        r#"<c:barChart><c:barDir val="col"/><c:grouping val="stacked"/><c:varyColors val="0"/>{bars}<c:gapWidth val="50"/><c:overlap val="100"/>{AXES}</c:barChart><c:lineChart><c:grouping val="standard"/><c:varyColors val="0"/>{lines}<c:marker val="1"/>{AXES}</c:lineChart>"#
    );
    (plot, unlisted, Some(bounds))
}

/// The sizes of a bubble series: the cells, or ones without a size column.
pub(crate) fn size_xml(s: &Series, reference: impl Fn(((i32, i32), (i32, i32))) -> String, cache: impl Fn(&[Option<f64>]) -> String) -> String {
    match s.sizes_ref {
        Some(r) => format!(r#"<c:bubbleSize><c:numRef><c:f>{}</c:f>{}</c:numRef></c:bubbleSize>"#, reference(r), cache(&s.sizes)),
        None => {
            let lit = num_lit(&s.sizes);
            format!("<c:bubbleSize>{}</c:bubbleSize>", lit.trim_start_matches("<c:val>").trim_end_matches("</c:val>"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extras::{Chart, ChartKind};
    use crate::refs::Axis;
    use crate::workbook::CellRange;
    use crate::Workbook;

    fn book(rows: &[&[&str]]) -> Workbook {
        let mut wb = Workbook::new().unwrap();
        let cells: Vec<_> = rows.iter().enumerate()
            .flat_map(|(i, r)| r.iter().enumerate().map(move |(j, v)| (i as i32 + 1, j as i32 + 1, v.to_string())))
            .collect();
        wb.set_inputs(0, &cells).unwrap();
        wb
    }

    fn saved(wb: &mut Workbook, name: &str) -> (std::path::PathBuf, String) {
        let path = crate::project::new_work_dir().unwrap().join(name);
        wb.save_xlsx(&path).unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut xml = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("xl/charts/chart1.xml").unwrap(), &mut xml).unwrap();
        (path, xml)
    }

    #[test]
    fn quartiles_whiskers_and_outliers() {
        // Excel: QUARTILE.EXC of 1..=8 is 2.25 and 6.75, QUARTILE.INC 2.75 and 6.25.
        let mut v: Vec<f64> = (1..=8).map(f64::from).collect();
        let exc = box_stats(&mut v, false).unwrap();
        assert_eq!((exc.q1, exc.median, exc.q3, exc.mean), (2.25, 4.5, 6.75, 4.5));
        let inc = box_stats(&mut v, true).unwrap();
        assert_eq!((inc.q1, inc.median, inc.q3), (2.75, 4.5, 6.25));
        assert_eq!((inc.low, inc.high, inc.outliers.len()), (1.0, 8.0, 0));

        let mut v = [30.0, -40.0, 3.0, 1.0, 2.0, 4.0, 5.0];
        let b = box_stats(&mut v, false).unwrap();
        assert_eq!((b.q1, b.median, b.q3, b.low, b.high), (1.0, 3.0, 5.0, 1.0, 5.0));
        assert_eq!(b.outliers, [-40.0, 30.0]);
        // Too few values for the exclusive method: the ends stand in.
        let b = box_stats(&mut [7.0, 9.0], false).unwrap();
        assert_eq!((b.q1, b.median, b.q3), (7.0, 8.0, 9.0));
        assert_eq!(box_stats(&mut [], true), None);
        // Many outliers are thinned, keeping the farthest.
        let mut v = vec![0.0; 1000];
        v.extend((1..=300).map(f64::from));
        let b = box_stats(&mut v, false).unwrap();
        assert_eq!((b.outliers.len(), b.outliers[0], b.outliers[99]), (MAX_OUTLIERS, 1.0, 300.0));
    }

    #[test]
    fn a_box_plot_groups_by_category_and_round_trips() {
        let mut wb = book(&[
            &["반", "국어", "수학"],
            &["A", "1", "-10"], &["A", "2", "-8"], &["B", "10", "4"], &["A", "3", "-6"], &["B", "11", "6"], &["B", "90", "5"], &["B", "12", ""],
            &["B", "13", "7"], &["B", "14", "8"],
        ]);
        let mut c = wb.add_chart(0, ChartKind::BoxPlot, CellRange { r0: 1, c0: 1, r1: 10, c1: 3 }).unwrap();
        assert!(!c.legend);
        c.legend = true;
        c.data_labels = true;
        c.quartile_inclusive = true;
        wb.update_chart(c.clone()).unwrap();
        let data = wb.chart_data(c.id).unwrap();
        assert_eq!(data.categories, ["A", "B"]);
        let boxes = data.boxes.as_ref().unwrap();
        assert_eq!((boxes.len(), boxes[0][0].as_ref().unwrap().median), (2, 2.0));
        assert_eq!(boxes[0][1].as_ref().unwrap().outliers, [90.0]);
        assert_eq!(boxes[1][0].as_ref().unwrap().median, -8.0);

        let (path, xml) = saved(&mut wb, "b.xlsx");
        let doc = roxmltree::Document::parse(&xml).unwrap();
        // Seven stacked series for each data series; whiskers, mean, one outlier.
        let count = |plot: &str| doc.descendants().find(|n| n.has_tag_name(plot)).unwrap().children().filter(|n| n.has_tag_name("ser")).count();
        assert_eq!((count("barChart"), count("lineChart")), (14, 4));
        assert_eq!(doc.descendants().filter(|n| n.has_tag_name("errBars")).count(), 2);
        let listed = 14 + 4 - doc.descendants().filter(|n| n.has_tag_name("legendEntry")).count();
        assert_eq!(listed, 2);
        assert!(xml.contains("<c:min val=") && !xml.contains("errDir"));
        // The stacked bands of the box below zero go down.
        assert!(xml.contains("<c:v>-"));

        let mut back = Workbook::open_xlsx(&path).unwrap();
        let b = back.charts(0).remove(0);
        assert_eq!((b.kind, b.quartile_inclusive, b.range.as_str(), b.legend), (ChartKind::BoxPlot, true, "A1:C10", true));
        // Hidden rows leave the box.
        back.set_hidden(0, Axis::Row, 7, 7, true).unwrap();
        assert!(back.chart_data(b.id).unwrap().boxes.unwrap()[0][1].as_ref().unwrap().outliers.is_empty());

        let project = path.with_file_name("b.cellx");
        crate::project::save_project(&mut wb, &project).unwrap();
        let b = crate::project::open_project(&project).unwrap().charts(0).remove(0);
        assert_eq!((b.kind, b.quartile_inclusive), (ChartKind::BoxPlot, true));
    }

    #[test]
    fn a_box_plot_without_categories_has_one_box_a_column() {
        let mut wb = book(&[&["a", "b"], &["1", "2"], &["3", "4"], &["5", "9"]]);
        let c = wb.add_chart(0, ChartKind::BoxPlot, CellRange { r0: 1, c0: 1, r1: 4, c1: 2 }).unwrap();
        let data = wb.chart_data(c.id).unwrap();
        assert_eq!((data.categories.clone(), data.series.len()), (vec![String::new()], 2));
        let xml = saved(&mut wb, "n.xlsx").1;
        assert!(xml.contains("<c:v>a</c:v>") && xml.contains("<c:v>b</c:v>"));
    }

    #[test]
    fn a_bubble_chart_reads_x_y_and_size_and_round_trips() {
        let mut wb = book(&[&["x", "매출", "점유율"], &["1", "10", "5"], &["2", "-20", "-3"], &["3", "30", ""], &["4", "15", "20"]]);
        let mut c = wb.add_chart(0, ChartKind::Bubble, CellRange { r0: 1, c0: 1, r1: 5, c1: 3 }).unwrap();
        c.data_labels = true;
        wb.update_chart(c.clone()).unwrap();
        let data = wb.chart_data(c.id).unwrap();
        assert_eq!(data.series.len(), 1);
        assert_eq!(data.series[0].name, "매출");
        assert_eq!(data.x_values, Some(vec![Some(1.0), Some(2.0), Some(3.0), Some(4.0)]));
        assert_eq!(data.series[0].sizes, [Some(5.0), Some(-3.0), None, Some(20.0)]);

        let (path, xml) = saved(&mut wb, "u.xlsx");
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let plot = doc.descendants().find(|n| n.has_tag_name("bubbleChart")).unwrap();
        let names: Vec<_> = plot.children().map(|n| n.tag_name().name()).collect();
        assert_eq!(names, ["varyColors", "ser", "bubbleScale", "showNegBubbles", "sizeRepresents", "axId", "axId"]);
        let ser: Vec<_> = plot.children().nth(1).unwrap().children().map(|n| n.tag_name().name()).collect();
        assert_eq!(ser, ["idx", "order", "tx", "spPr", "invertIfNegative", "dLbls", "xVal", "yVal", "bubbleSize", "bubble3D"]);
        assert!(xml.contains("$C$2:$C$5"));

        let back = Workbook::open_xlsx(&path).unwrap();
        let b = back.charts(0).remove(0);
        assert_eq!((b.kind, b.range.as_str(), b.series_in_rows), (ChartKind::Bubble, "A1:C5", false));
        assert_eq!(back.chart_data(b.id).unwrap().series[0].sizes, data.series[0].sizes);
    }

    #[test]
    fn bubble_columns_pair_up_without_x_and_text_x_counts() {
        let mut wb = book(&[&["y", "크기"], &["1", "2"], &["3", "4"]]);
        let c = wb.add_chart(0, ChartKind::Bubble, CellRange { r0: 1, c0: 1, r1: 3, c1: 2 }).unwrap();
        let data = wb.chart_data(c.id).unwrap();
        assert_eq!((data.series.len(), data.x_values.clone()), (1, None));
        assert_eq!(data.series[0].sizes, [Some(2.0), Some(4.0)]);

        let mut wb = book(&[&["", "값", "크기"], &["가", "1", "2"], &["나", "3", "4"], &["다", "5", "6"]]);
        let c: Chart = wb.add_chart(0, ChartKind::Bubble, CellRange { r0: 1, c0: 1, r1: 4, c1: 3 }).unwrap();
        let data = wb.chart_data(c.id).unwrap();
        assert_eq!((data.categories.clone(), data.x_values.clone()), (vec!["가".to_string(), "나".into(), "다".into()], None));
        assert!(saved(&mut wb, "t.xlsx").1.contains("<c:xVal><c:strRef>"));
    }
}
