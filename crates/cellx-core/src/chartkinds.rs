//! Histogram and waterfall charts: charts that draw something worked out from
//! the cells (counts per bin, floating bars) instead of the cells themselves.
//!
//! Excel 2016 has its own kind of part for them (`cx:chart`). CellX saves them
//! as ordinary column charts that look the same, with the computed numbers as
//! literals, because a part Excel cannot read makes it call the file corrupt.
//! What the chart was made from goes in an extension element (`c:extLst`),
//! which other programs ignore and CellX reads back, computing the chart anew.

use serde::{Deserialize, Serialize};

use crate::chartkeep::format::ChartFormat;
use crate::extras::{Chart, ChartData, ChartKind, Series, WaterfallBar};
use crate::ooxml::{abs_range, esc, str_cache, ChartXml};
use crate::{CellxError, Result};

/// More bins than this cannot be told apart on a chart.
pub const MAX_BINS: u32 = 1000;

/// How a histogram divides its values.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
pub enum HistogramBins {
    /// Scott's normal reference rule, as Excel's automatic bins.
    #[default]
    Auto,
    Width(f64),
    Count(u32),
}

/// `#RRGGBB` colors of the rising, falling and total bars of a waterfall.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct WaterfallColors {
    pub up: String,
    pub down: String,
    pub total: String,
}

impl Default for WaterfallColors {
    /// The first three Office accents, as in Excel.
    fn default() -> Self {
        WaterfallColors { up: "#4472C4".into(), down: "#ED7D31".into(), total: "#A5A5A5".into() }
    }
}

fn is_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Refuses settings that cannot be drawn.
pub fn check(chart: &Chart) -> Result<()> {
    let bins_ok = match chart.bins {
        HistogramBins::Auto => true,
        HistogramBins::Width(w) => w.is_finite() && w > 0.0,
        HistogramBins::Count(n) => (1..=MAX_BINS).contains(&n),
    };
    if !bins_ok {
        return Err(CellxError::Calc(format!("구간 너비는 0보다 크고 구간 수는 1~{MAX_BINS}이어야 합니다")));
    }
    let c = &chart.waterfall_colors;
    if ![&c.up, &c.down, &c.total].into_iter().all(|s| is_color(s)) {
        return Err(CellxError::Calc("폭포 차트 색이 올바르지 않습니다".into()));
    }
    Ok(())
}

// ---------------------------------------------------------------- histogram

/// Rounded to two significant digits, so that the bin edges are readable.
fn round_width(w: f64) -> f64 {
    let mag = 10f64.powf(w.log10().floor() - 1.0);
    let r = (w / mag).round() * mag;
    if r.is_finite() && r > 0.0 { r } else { w }
}

/// 3.49·σ·n^(-1/3), with the sample standard deviation.
fn scott_width(values: &[f64]) -> f64 {
    let n = values.len() as f64;
    if n < 2.0 {
        return 0.0;
    }
    let mean = values.iter().sum::<f64>() / n;
    let var = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1.0);
    3.49 * var.sqrt() / n.cbrt()
}

/// An edge with a few digits more than the width needs.
fn edge_text(v: f64, width: f64) -> String {
    if v != 0.0 && !(1e-9..1e15).contains(&v.abs()) {
        return format!("{v:.4e}");
    }
    let digits = (4.0 - width.abs().log10().floor()).clamp(0.0, 12.0) as usize;
    let s = format!("{v:.digits$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s };
    if s == "-0" { "0".into() } else { s.into() }
}

/// Labels and counts of the bins: `[a, b]`, then `(b, c]` and so on, like Excel.
pub fn histogram(values: &[f64], bins: HistogramBins) -> (Vec<String>, Vec<u64>) {
    let Some(min) = values.iter().copied().reduce(f64::min) else { return (Vec::new(), Vec::new()) };
    let max = values.iter().copied().fold(min, f64::max);
    let span = max - min;
    // Edges that computing in binary put a hair off still count as edges.
    let up = |x: f64| (x - 1e-9).ceil().max(1.0);
    let (mut width, mut n) = match bins {
        HistogramBins::Count(n) => (span / n.max(1) as f64, n.clamp(1, MAX_BINS) as f64),
        HistogramBins::Width(w) => (w, up(span / w)),
        HistogramBins::Auto => {
            let w = round_width(scott_width(values));
            (w, up(span / w))
        }
    };
    if span == 0.0 || !span.is_finite() || !width.is_finite() || width <= 0.0 {
        // All values alike (or too far apart to divide): one bin.
        let fixed = match bins {
            HistogramBins::Width(w) if span == 0.0 => w,
            _ => 1.0,
        };
        (width, n) = (if span > 0.0 && span.is_finite() { span } else { fixed }, 1.0);
    } else if n > MAX_BINS as f64 {
        (width, n) = (span / MAX_BINS as f64, MAX_BINS as f64);
    }
    let n = n as usize;
    let mut counts = vec![0u64; n];
    for v in values {
        let i = (up((v - min) / width) as usize).clamp(1, n) - 1;
        counts[i] += 1;
    }
    let edge = |i: usize| edge_text(min + i as f64 * width, width);
    let labels = (0..n).map(|i| format!("{}{}, {}]", if i == 0 { '[' } else { '(' }, edge(i), edge(i + 1))).collect();
    (labels, counts)
}

// ---------------------------------------------------------------- waterfall

/// Where each bar starts and ends. A total stands on the axis with its own
/// value, and the bars after it go on from there; a total without a value
/// shows the sum so far. `skip` marks hidden points.
pub fn waterfall(values: &[Option<f64>], is_total: impl Fn(usize) -> bool, skip: impl Fn(usize) -> bool) -> Vec<WaterfallBar> {
    let mut sum = 0.0;
    values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            if skip(i) {
                return WaterfallBar { from: sum, to: sum, total: false };
            }
            let total = is_total(i);
            let from = if total { 0.0 } else { sum };
            sum = if total { v.unwrap_or(sum) } else { tidy(sum + v.unwrap_or(0.0)) };
            WaterfallBar { from, to: sum, total }
        })
        .collect()
}

/// Drops the noise of binary fractions (0.1 + 0.2).
fn tidy(v: f64) -> f64 {
    format!("{v:.14e}").parse().unwrap_or(v)
}

/// Turns the cells of a histogram or waterfall, with its hidden points marked,
/// into what is drawn. Both have one series: the first one not hidden.
pub fn derive(chart: &Chart, mut data: ChartData) -> ChartData {
    if !chart.kind.derived() {
        return data;
    }
    if chart.kind == ChartKind::BoxPlot {
        return crate::bubblebox::derive_boxes(data, chart.quartile_inclusive);
    }
    let first = (0..data.series.len()).find(|i| !data.hidden_series.contains(i));
    data.series = first.map(|i| data.series.swap_remove(i)).into_iter().collect();
    data.hidden_series.clear();
    if data.title.is_empty() {
        if let Some(s) = data.series.first().filter(|s| s.name_ref.is_some()) {
            data.title = s.name.clone();
        }
    }
    let hidden: std::collections::HashSet<usize> = data.hidden_points.iter().copied().collect();
    let Some(s) = data.series.first_mut() else { return data };
    if chart.kind == ChartKind::Funnel {
        data.note = crate::stockfunnel::drop_negatives(s, &hidden).then(|| "negative".into());
    } else if chart.kind == ChartKind::Histogram {
        let values: Vec<f64> =
            s.values.iter().enumerate().filter(|(i, _)| !hidden.contains(i)).filter_map(|(_, v)| *v).filter(|v| v.is_finite()).collect();
        let (labels, counts) = histogram(&values, chart.bins);
        s.values = counts.into_iter().map(|c| Some(c as f64)).collect();
        data.categories = labels;
        data.categories_ref = None;
        data.hidden_points.clear();
    } else {
        let totals: std::collections::HashSet<usize> = chart.totals.iter().filter_map(|t| t.checked_sub(data.first_point)).collect();
        let bars = waterfall(&s.values, |i| totals.contains(&i), |i| hidden.contains(&i));
        for (v, b) in s.values.iter_mut().zip(&bars) {
            if b.total {
                *v = Some(b.to);
            }
        }
        data.waterfall = Some(bars);
    }
    data
}

impl Chart {
    /// Rows or columns were inserted or deleted where the data is, and `range`
    /// is where it is now: the totals stay with their cells.
    pub(crate) fn shift_totals(&mut self, range: &str, shift: impl Fn(i32) -> Option<i32>) {
        let start = |range: &str, in_rows: bool| {
            crate::extras::parse_range(range).map(|(_, r0, c0, _, _)| if in_rows { c0 } else { r0 })
        };
        let (Some(old), Some(new)) = (start(&self.range, self.series_in_rows), start(range, self.series_in_rows)) else { return };
        self.totals = self.totals.iter()
            .filter_map(|t| shift(old + i32::try_from(*t).ok()?))
            .filter_map(|cell| usize::try_from(cell - new).ok())
            .collect();
    }
}

// ---------------------------------------------------------------- xlsx

/// The extension CellX's own settings are kept in.
pub(crate) const EXT_URI: &str = "{6B1D3C52-8E0F-4B7A-9A43-CE11C4A27001}";
const EXT_NS: &str = "https://github.com/card1001/cellx/chart";

/// What a derived chart was made from.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ChartSource {
    pub kind: ChartKind,
    pub range: String,
    pub series_in_rows: bool,
    pub data_labels: bool,
    #[serde(default)]
    pub bins: HistogramBins,
    #[serde(default)]
    pub totals: Vec<usize>,
    #[serde(default)]
    pub waterfall_colors: WaterfallColors,
    #[serde(default)]
    pub quartile_inclusive: bool,
    /// Kept here because the plot is made anew from these settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<ChartFormat>,
}

impl ChartSource {
    pub fn of(c: &Chart) -> Option<ChartSource> {
        c.kind.derived().then(|| ChartSource {
            kind: c.kind,
            range: c.range.clone(),
            series_in_rows: c.series_in_rows,
            data_labels: c.data_labels,
            bins: c.bins,
            totals: c.totals.clone(),
            waterfall_colors: c.waterfall_colors.clone(),
            quartile_inclusive: c.quartile_inclusive,
            // The file no longer has what was taken away.
            format: c.format.clone().map(|f| ChartFormat { reset: false, ..f }).filter(|f| *f != ChartFormat::default()),
        })
    }

    pub(crate) fn ext_xml(&self) -> String {
        let json = serde_json::to_string(self).unwrap_or_default();
        format!(r#"<c:extLst><c:ext uri="{EXT_URI}" xmlns:cellx="{EXT_NS}"><cellx:source>{}</cellx:source></c:ext></c:extLst>"#, esc(&json))
    }

    pub(crate) fn read(doc: &roxmltree::Document) -> Option<ChartSource> {
        let ext = doc.root_element().children().find(|n| n.has_tag_name("extLst"))?
            .children().find(|n| n.has_tag_name("ext") && n.attribute("uri") == Some(EXT_URI))?;
        let mut source: ChartSource = serde_json::from_str(ext.children().find(|n| n.has_tag_name((EXT_NS, "source")))?.text()?).ok()?;
        source.format = source.format.filter(|f| f.check().is_ok());
        let c = &source.waterfall_colors;
        let colors_ok = [&c.up, &c.down, &c.total].into_iter().all(|s| is_color(s));
        ((source.kind.derived() && source.kind != ChartKind::Treemap || source.kind.stock()) && colors_ok && crate::extras::parse_range(&source.range).is_some()).then_some(source)
    }
}

pub(crate) fn num_lit(values: &[Option<f64>]) -> String {
    let pts: String = values
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|v| format!(r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#)))
        .collect();
    format!(r#"<c:val><c:numLit><c:formatCode>General</c:formatCode><c:ptCount val="{}"/>{pts}</c:numLit></c:val>"#, values.len())
}

pub(crate) fn str_lit(values: &[String]) -> String {
    let pts: String = values.iter().enumerate().map(|(i, v)| format!(r#"<c:pt idx="{i}"><c:v>{}</c:v></c:pt>"#, esc(v))).collect();
    format!(r#"<c:cat><c:strLit><c:ptCount val="{}"/>{pts}</c:strLit></c:cat>"#, values.len())
}

/// The name cell of the data, so that a program that drops CellX's extension
/// still leaves the chart tied to its sheet.
pub(crate) fn name_xml(ch: &ChartXml, s: Option<&Series>) -> String {
    match s.and_then(|s| s.name_ref.map(|cell| (s, cell))) {
        Some((s, cell)) => format!(
            r#"<c:tx><c:strRef><c:f>{}</c:f>{}</c:strRef></c:tx>"#,
            esc(&abs_range(&ch.data_sheet, (cell, cell))),
            str_cache(std::slice::from_ref(&s.name))
        ),
        None => format!("<c:tx><c:v>{}</c:v></c:tx>", esc(s.map_or("계열1", |s| s.name.as_str()))),
    }
}

pub(crate) const SHOW: &str = r#"<c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/>"#;
pub(crate) const AXES: &str = r#"<c:axId val="111111111"/><c:axId val="222222222"/>"#;

fn fill(color: &str) -> String {
    format!(r#"<c:spPr><a:solidFill><a:srgbClr val="{}"/></a:solidFill></c:spPr>"#, color.trim_start_matches('#'))
}

/// The plot of a derived chart, the legend entries to leave out, and bounds of
/// the value axis when they are not left to the program.
pub(crate) fn plot_xml(ch: &ChartXml, source: &ChartSource) -> (String, Vec<usize>, Option<(f64, f64)>) {
    let s = ch.data.series.first();
    match source.kind {
        ChartKind::BoxPlot => crate::bubblebox::box_xml(ch, source.data_labels),
        ChartKind::Histogram => (histogram_xml(ch, s, source.data_labels), Vec::new(), None),
        ChartKind::Funnel => crate::stockfunnel::funnel_xml(ch, s, source.data_labels),
        _ => {
            let (plot, unlisted) = waterfall_xml(ch, s, source);
            (plot, unlisted, None)
        }
    }
}

fn histogram_xml(ch: &ChartXml, s: Option<&Series>, labels: bool) -> String {
    // A chart without numbers still needs a point to be a valid series.
    let (cats, vals) = match s {
        Some(s) if !s.values.is_empty() => (str_lit(&ch.data.categories), num_lit(&s.values)),
        _ => (str_lit(&[" ".to_string()]), num_lit(&[Some(0.0)])),
    };
    let labels = if labels { format!(r#"<c:dLbls><c:dLblPos val="outEnd"/>{SHOW}</c:dLbls>"#) } else { String::new() };
    // White edges tell neighbouring bars apart, as in Excel.
    let sppr = r#"<c:spPr><a:solidFill><a:srgbClr val="4472C4"/></a:solidFill><a:ln w="9525"><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill></a:ln></c:spPr>"#;
    format!(
        r#"<c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:varyColors val="0"/><c:ser><c:idx val="0"/><c:order val="0"/>{}{sppr}<c:invertIfNegative val="0"/>{labels}{cats}{vals}</c:ser><c:gapWidth val="0"/>{AXES}</c:barChart>"#,
        name_xml(ch, s)
    )
}

/// Stacked columns: an invisible base below each bar, then the bar in the
/// series of its color. Excel stacks values below zero apart from those above,
/// so a bar across zero has a part in each.
fn waterfall_xml(ch: &ChartXml, s: Option<&Series>, source: &ChartSource) -> (String, Vec<usize>) {
    let d = &ch.data;
    let hidden: std::collections::HashSet<usize> = d.hidden_points.iter().copied().collect();
    let bars: Vec<(usize, &WaterfallBar, Option<f64>)> = d.waterfall.iter().flatten().enumerate()
        .filter(|(i, _)| !hidden.contains(i))
        .map(|(i, b)| (i, b, s.and_then(|s| s.values.get(i).copied().flatten())))
        .collect();
    let n = bars.len().max(1);
    let mut base = vec![None; n];
    // Rise, fall, total, and the parts of rises and falls below zero.
    let mut parts: [Vec<Option<f64>>; 5] = std::array::from_fn(|_| vec![None; n]);
    let mut crossing: [Vec<(usize, f64)>; 2] = [Vec::new(), Vec::new()];
    for (k, (_, b, v)) in bars.iter().enumerate() {
        let Some(v) = v else { continue };
        let (lo, hi) = (b.from.min(b.to), b.from.max(b.to));
        let color = if b.total { 2 } else if *v < 0.0 { 1 } else { 0 };
        if lo < 0.0 && hi > 0.0 {
            parts[color][k] = Some(hi);
            parts[color + 3][k] = Some(lo);
            crossing[color].push((k, *v));
        } else if lo >= 0.0 {
            base[k] = Some(lo);
            parts[color][k] = Some(tidy(hi - lo));
        } else {
            base[k] = Some(hi);
            parts[color][k] = Some(tidy(lo - hi));
        }
    }
    if bars.is_empty() {
        base[0] = Some(0.0);
    }
    // Literals like the numbers: LibreOffice draws no bars when the labels are
    // cells and the numbers are not.
    let cats = if bars.is_empty() {
        str_lit(&[" ".to_string()])
    } else {
        str_lit(&bars.iter().map(|(i, ..)| d.categories.get(*i).cloned().unwrap_or_default()).collect::<Vec<_>>())
    };
    // Bars hold lengths; the formats give rises and falls their sign back.
    let label = |i: usize| -> String {
        if !source.data_labels {
            return String::new();
        }
        let format = match i {
            0 => "General;General",
            1 => r#"\-General;\-General"#,
            _ => "General",
        };
        let own: String = crossing.get(i).into_iter().flatten().map(|(k, v)| format!(
            r#"<c:dLbl><c:idx val="{k}"/><c:tx><c:rich><a:bodyPr/><a:p><a:r><a:rPr lang="ko-KR"/><a:t>{v}</a:t></a:r></a:p></c:rich></c:tx><c:dLblPos val="ctr"/>{SHOW}</c:dLbl>"#
        )).collect();
        format!(r#"<c:dLbls>{own}<c:numFmt formatCode="{format}" sourceLinked="0"/><c:dLblPos val="ctr"/>{SHOW}</c:dLbls>"#)
    };
    let ser = |i: usize, tx: &str, sppr: &str, labels: &str, values: &[Option<f64>]| format!(
        r#"<c:ser><c:idx val="{i}"/><c:order val="{i}"/>{tx}{sppr}<c:invertIfNegative val="0"/>{labels}{cats}{}</c:ser>"#,
        num_lit(values)
    );
    let mut series = ser(0, &name_xml(ch, s), r#"<c:spPr><a:noFill/><a:ln><a:noFill/></a:ln></c:spPr>"#, "", &base);
    let c = &source.waterfall_colors;
    let mut unlisted = vec![0];
    let mut count = 1;
    for (i, (name, color)) in [("증가", &c.up), ("감소", &c.down), ("총계", &c.total), ("증가", &c.up), ("감소", &c.down)].into_iter().enumerate() {
        if i >= 3 {
            if crossing[i - 3].is_empty() {
                continue;
            }
            unlisted.push(count);
        }
        let labels = if i < 3 { label(i) } else { String::new() };
        series.push_str(&ser(count, &format!("<c:tx><c:v>{name}</c:v></c:tx>"), &fill(color), &labels, &parts[i]));
        count += 1;
    }
    (
        format!(r#"<c:barChart><c:barDir val="col"/><c:grouping val="stacked"/><c:varyColors val="0"/>{series}<c:gapWidth val="50"/><c:overlap val="100"/>{AXES}</c:barChart>"#),
        unlisted,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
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

    /// The literal numbers of each series, by point.
    fn literals(xml: &str) -> Vec<Vec<(usize, f64)>> {
        let doc = roxmltree::Document::parse(xml).unwrap();
        doc.descendants().filter(|n| n.has_tag_name("ser")).map(|s| {
            s.descendants().filter(|n| n.has_tag_name("numLit")).flat_map(|n| n.children().filter(|p| p.has_tag_name("pt")))
                .map(|p| (p.attribute("idx").unwrap().parse().unwrap(), p.first_element_child().unwrap().text().unwrap().parse().unwrap()))
                .collect()
        }).collect()
    }

    #[test]
    fn bins_by_width_count_and_scotts_rule() {
        let v = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 11.0];
        // Closed on the right; the first bin holds the minimum too.
        let (labels, counts) = histogram(&v, HistogramBins::Width(5.0));
        assert_eq!((labels, counts), (vec!["[1, 6]".to_string(), "(6, 11]".into()], vec![6, 4]));
        let (labels, counts) = histogram(&v, HistogramBins::Count(4));
        assert_eq!(labels, ["[1, 3.5]", "(3.5, 6]", "(6, 8.5]", "(8.5, 11]"]);
        assert_eq!(counts, [3, 3, 2, 2]);
        // s = 3.2042, n = 10: 3.49 * 3.2042 / 10^(1/3) = 5.19, so 5.2.
        let (labels, counts) = histogram(&v, HistogramBins::Auto);
        assert_eq!(labels, ["[1, 6.2]", "(6.2, 11.4]"]);
        assert_eq!(counts, [6, 4]);
    }

    #[test]
    fn bin_edges_survive_binary_fractions_and_odd_input() {
        let v: Vec<f64> = (0..=10).map(|i| i as f64 * 0.1).collect();
        let (labels, counts) = histogram(&v, HistogramBins::Width(0.1));
        assert_eq!(counts, [2, 1, 1, 1, 1, 1, 1, 1, 1, 1]);
        assert_eq!(labels[2], "(0.2, 0.3]");
        assert_eq!(histogram(&[], HistogramBins::Auto), (vec![], vec![]));
        assert_eq!(histogram(&[7.0; 5], HistogramBins::Auto), (vec!["[7, 8]".into()], vec![5]));
        assert_eq!(histogram(&[7.0], HistogramBins::Count(9)).1, [1]);
        assert_eq!(histogram(&[7.0, 7.0], HistogramBins::Width(2.0)).0, ["[7, 9]"]);
        // Never more bins than can be drawn, and every value in one of them.
        let (_, counts) = histogram(&[0.0, 1.0, 1e12], HistogramBins::Width(0.001));
        assert_eq!((counts.len(), counts.iter().sum::<u64>()), (MAX_BINS as usize, 3));
        assert_eq!(histogram(&[-1e308, 1e308], HistogramBins::Auto).1.iter().sum::<u64>(), 2);
    }

    #[test]
    fn a_histogram_counts_visible_numbers_and_round_trips() {
        let mut wb = book(&[&["점수"], &["1"], &["2"], &["없음"], &["3"], &["9"], &["10"], &["11"]]);
        let mut c = wb.add_chart(0, ChartKind::Histogram, CellRange { r0: 1, c0: 1, r1: 8, c1: 1 }).unwrap();
        c.bins = HistogramBins::Width(5.0);
        c.data_labels = true;
        c.category_axis_title = "점수 구간".into();
        wb.update_chart(c.clone()).unwrap();
        let data = wb.chart_data(c.id).unwrap();
        assert_eq!(data.categories, ["[1, 6]", "(6, 11]"]);
        assert_eq!(data.series[0].values, [Some(3.0), Some(3.0)]);
        assert_eq!(data.title, "점수");

        let (path, xml) = saved(&mut wb, "h.xlsx");
        assert!(xml.contains(r#"<c:gapWidth val="0"/>"#) && xml.contains("<c:strLit>"));
        assert_eq!(literals(&xml), [[(0, 3.0), (1, 3.0)]]);
        let mut back = Workbook::open_xlsx(&path).unwrap();
        let b = back.charts(0).remove(0);
        assert_eq!((b.kind, b.bins, b.range.as_str(), b.data_labels), (ChartKind::Histogram, c.bins, "A1:A8", true));
        assert_eq!(b.category_axis_title, "점수 구간");
        // Computed from the cells again: a hidden row and a new value count.
        back.set_inputs(0, &[(2, 1, "6".into())]).unwrap();
        back.set_hidden(0, Axis::Row, 8, 8, true).unwrap();
        assert_eq!(back.chart_data(b.id).unwrap().series[0].values, [Some(3.0), Some(2.0)]);
        assert_eq!(literals(&saved(&mut back, "h2.xlsx").1), [[(0, 3.0), (1, 2.0)]]);

        // The .cellx project keeps it as well.
        let project = path.with_file_name("h.cellx");
        crate::project::save_project(&mut wb, &project).unwrap();
        let b = crate::project::open_project(&project).unwrap().charts(0).remove(0);
        assert_eq!((b.kind, b.bins), (ChartKind::Histogram, c.bins));

        for bad in [HistogramBins::Width(0.0), HistogramBins::Width(f64::NAN), HistogramBins::Count(0), HistogramBins::Count(MAX_BINS + 1)] {
            assert!(wb.update_chart(Chart { bins: bad, ..c.clone() }).is_err());
        }
    }

    #[test]
    fn a_waterfall_floats_and_totals_stand_on_the_axis() {
        let bars = waterfall(&[Some(100.0), Some(-30.0), None, Some(70.0), Some(5.0), None], |i| i == 3 || i == 5, |_| false);
        let spans: Vec<_> = bars.iter().map(|b| (b.from, b.to, b.total)).collect();
        assert_eq!(spans, [(0.0, 100.0, false), (100.0, 70.0, false), (70.0, 70.0, false), (0.0, 70.0, true), (70.0, 75.0, false), (0.0, 75.0, true)]);
    }

    #[test]
    fn a_waterfall_round_trips_with_its_totals_and_colors() {
        let mut wb = book(&[&["항목", "금액"], &["시작", "10"], &["손실", "-15"], &["이익", "20"], &["끝", ""]]);
        let mut c = wb.add_chart(0, ChartKind::Waterfall, CellRange { r0: 1, c0: 1, r1: 5, c1: 2 }).unwrap();
        c.totals = vec![4];
        c.data_labels = true;
        c.waterfall_colors.up = "#00AA00".into();
        wb.update_chart(c.clone()).unwrap();
        let data = wb.chart_data(c.id).unwrap();
        assert_eq!((data.first_point, data.categories.len()), (1, 4));
        assert_eq!(data.waterfall.as_ref().unwrap()[3], WaterfallBar { from: 0.0, to: 15.0, total: true });

        let (path, xml) = saved(&mut wb, "w.xlsx");
        // Base, rise, fall, total, and the parts of the two bars across zero below it.
        assert_eq!(literals(&xml), [
            vec![(0, 0.0), (3, 0.0)],
            vec![(0, 10.0), (2, 15.0)],
            vec![(1, 10.0)],
            vec![(3, 15.0)],
            vec![(2, -5.0)],
            vec![(1, -5.0)],
        ]);
        assert!(xml.contains(r#"<c:grouping val="stacked"/>"#) && xml.contains(r#"<a:srgbClr val="00AA00"/>"#));
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let unlisted: Vec<_> = doc.descendants().filter(|n| n.has_tag_name("legendEntry")).map(|n| n.first_element_child().unwrap().attribute("val").unwrap()).collect();
        assert_eq!(unlisted, ["0", "4", "5"]);
        assert!(xml.contains("<a:t>-15</a:t>") && xml.contains("<a:t>20</a:t>"));

        let mut back = Workbook::open_xlsx(&path).unwrap();
        let b = back.charts(0).remove(0);
        assert_eq!((b.kind, &b.totals, &b.waterfall_colors, b.data_labels), (ChartKind::Waterfall, &c.totals, &c.waterfall_colors, true));
        // A row put in before the total moves it along; deleting it drops it.
        back.insert_rows(0, 3, 1).unwrap();
        assert_eq!(back.charts(0)[0].totals, [5]);
        back.delete_rows(0, 6, 1).unwrap();
        assert!(back.charts(0)[0].totals.is_empty());
        assert!(wb.update_chart(Chart { waterfall_colors: WaterfallColors { up: "red\"/>".into(), ..Default::default() }, ..c }).is_err());
    }

    #[test]
    fn a_radar_round_trips_and_a_file_s_own_is_kept() {
        let mut wb = book(&[&["", "x", "y"], &["a", "1", "2"], &["b", "3", "4"], &["c", "5", "6"]]);
        let mut c = wb.add_chart(0, ChartKind::Radar, CellRange { r0: 1, c0: 1, r1: 4, c1: 3 }).unwrap();
        c.trendline = true;
        c.category_axis_title = "없음".into();
        wb.update_chart(c.clone()).unwrap();
        let (path, xml) = saved(&mut wb, "r.xlsx");
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let radar = doc.descendants().find(|n| n.has_tag_name("radarChart")).unwrap();
        let names: Vec<_> = radar.children().map(|n| n.tag_name().name()).collect();
        assert_eq!(names, ["radarStyle", "varyColors", "ser", "ser", "axId", "axId"]);
        // A radar has no trendline, smoothing or axis titles.
        assert!(!xml.contains("trendline") && !xml.contains("smooth") && !xml.contains("없음"));

        // Another program's filled radar is written back byte for byte.
        let filled = xml.replace(r#"radarStyle val="marker""#, r#"radarStyle val="filled""#);
        let mut zin = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for i in 0..zin.len() {
            let mut f = zin.by_index(i).unwrap();
            let name = f.name().unwrap().to_string();
            let mut data = Vec::new();
            std::io::Read::read_to_end(&mut f, &mut data).unwrap();
            if name == "xl/charts/chart1.xml" { data = filled.clone().into_bytes(); }
            out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut out, &data).unwrap();
        }
        std::fs::write(&path, out.finish().unwrap().into_inner()).unwrap();
        let mut back = Workbook::open_xlsx(&path).unwrap();
        let b = back.charts(0).remove(0);
        assert_eq!((b.kind, b.range.as_str()), (ChartKind::Radar, "A1:C4"));
        assert_eq!(saved(&mut back, "r2.xlsx").1, filled);
    }
}
