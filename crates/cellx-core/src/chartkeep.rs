//! Charts read from an xlsx file keep the file's own chart part. An unchanged
//! chart is written back as it was; a changed one gets only the matching
//! elements of that part changed, so that colors, fonts, gridlines, number
//! formats, markers, axis scales and everything else CellX does not know about
//! stay (`patched`). What cannot be changed in place is written by CellX and
//! takes over the formatting that still applies.
//!
//! `ChartLook` is the part of that formatting the app draws, with what the
//! user set in CellX (`format`) on top.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::extras::{parse_range, Chart, ChartData, ChartGrouping, ChartKind, Series};
use crate::ooxml::{esc, ChartXml};
use crate::refs;
use crate::value::Scalar;
use crate::xmltree::{parse, El, Node};

#[path = "chartformat.rs"]
pub mod format;

const C_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const A_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
/// The unique id of a series, which a copy of the series must not share.
const UNIQUE_ID: &str = "{C3380CC4-5D6E-409C-BE32-E72D297353CC}";

/// A part a chart refers to (style, colors, user shapes, embedded workbook).
#[derive(Debug, Clone)]
pub struct RelatedPart {
    pub id: String,
    pub kind: String,
    /// A target outside the file; the rest is then empty.
    pub external: Option<String>,
    pub name: String,
    pub bytes: Vec<u8>,
    pub content_type: Option<String>,
    pub related: Vec<RelatedPart>,
}

/// What the drawing says about the frame of a chart besides its place.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frame {
    pub name: String,
    pub descr: Option<String>,
    pub title: Option<String>,
    pub edit_as: Option<String>,
}

/// A chart part of an xlsx file, as it was read.
#[derive(Debug)]
pub struct ChartFile {
    pub xml: String,
    pub parts: Vec<RelatedPart>,
    pub frame: Frame,
    /// The references of the part, in the order they stand in it.
    refs: Vec<String>,
    /// Its series, in the order of the data (`c:order`).
    series: Vec<FileSeries>,
    /// The reference (index into `refs`) the title shows, if it shows a cell.
    title_ref: Option<usize>,
    value_axis: AxisLook,
    x_axis: AxisLook,
    gap_width: Option<f64>,
    overlap: Option<f64>,
    /// Title, legend and chart area, whatever the plot becomes.
    outer: ChartLook,
    plot_area: AreaLook,
}

/// A series of the file; the numbers are indexes into `refs`.
#[derive(Debug)]
struct FileSeries {
    name: Option<usize>,
    /// A name typed into the chart.
    typed_name: Option<String>,
    categories: Option<usize>,
    values: usize,
    sizes: Option<usize>,
    look: SeriesLook,
    /// Its labels, also those not shown.
    labels: Option<LabelLook>,
}

/// What changes with the workbook while the chart is the one of the file.
#[derive(Debug, Clone, PartialEq)]
struct Followed {
    /// The chart as it would be without the user's changes to it.
    base: Chart,
    refs: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ChartOriginal {
    pub file: Arc<ChartFile>,
    followed: Arc<Followed>,
}

impl PartialEq for ChartOriginal {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.file, &other.file) && (Arc::ptr_eq(&self.followed, &other.followed) || self.followed == other.followed)
    }
}

/// Colors of a series or point; `none` where the file turns it off.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct SeriesLook {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
    /// In pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker: Option<String>,
    /// `a:prstDash`, when not solid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dash: Option<String>,
    /// Shape of the markers (`c:symbol`), when the file names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    /// Size of the markers in points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<LabelLook>,
    /// Points with a formatting of their own.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub points: BTreeMap<usize, SeriesLook>,
}

fn plain<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// Text unlike the one CellX draws by itself.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct TextLook {
    /// In points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "plain")]
    pub bold: bool,
}

/// What the labels of a series say, and how.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct LabelLook {
    pub value: bool,
    #[serde(default, skip_serializing_if = "plain")]
    pub category: bool,
    #[serde(default, skip_serializing_if = "plain")]
    pub series: bool,
    #[serde(default, skip_serializing_if = "plain")]
    pub percent: bool,
    /// `c:dLblPos`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Between the parts, when not a comma.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separator: Option<String>,
    #[serde(default, skip_serializing_if = "plain")]
    pub text: TextLook,
}

impl LabelLook {
    fn shown(&self) -> bool {
        self.value || self.category || self.series || self.percent
    }
}

/// The chart area or the plot area.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct AreaLook {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
    /// In pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dash: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct AxisLook {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    /// A number format of the axis itself, not the one of the cells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// The base of a logarithmic scale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<f64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reversed: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Gridlines unlike those CellX draws by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub major_grid: Option<GridLook>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minor_grid: Option<GridLook>,
    #[serde(default, skip_serializing_if = "plain")]
    pub text: TextLook,
    /// Of the axis title.
    #[serde(default, skip_serializing_if = "plain")]
    pub title: TextLook,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct GridLook {
    pub show: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// In pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dash: Option<String>,
}

/// The formatting of a chart that CellX draws: the file's, and the user's.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ChartLook {
    /// For each series of the chart data.
    pub series: Vec<Option<SeriesLook>>,
    pub value_axis: AxisLook,
    /// The category axis, or the X axis of a scatter or bubble chart.
    pub x_axis: AxisLook,
    /// Of the bars, in %, when not the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlap: Option<f64>,
    /// `t`, `l`, `r` or `tr`; nothing for the bottom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legend_position: Option<String>,
    #[serde(default, skip_serializing_if = "plain")]
    pub legend: TextLook,
    #[serde(default, skip_serializing_if = "plain")]
    pub title: TextLook,
    /// Of the series that have none of their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<LabelLook>,
    #[serde(default, skip_serializing_if = "plain")]
    pub chart_area: AreaLook,
    #[serde(default, skip_serializing_if = "plain")]
    pub plot_area: AreaLook,
}

/// The cells a cache is filled from.
pub(crate) struct Cells<'a> {
    pub sheet: &'a dyn Fn(&str) -> Option<u32>,
    pub value: &'a dyn Fn(u32, i32, i32) -> Scalar,
    pub text: &'a dyn Fn(u32, i32, i32) -> String,
    /// Last used row and column.
    pub used: &'a dyn Fn(u32) -> (i32, i32),
}

impl Chart {
    /// Keeps what follows the workbook in step with an insertion, a deletion
    /// or a rename; `f` gives a reference its new text.
    pub(crate) fn follow_original(&mut self, f: impl Fn(&str) -> String) {
        if let Some(mut o) = self.original.take() {
            let s = Arc::make_mut(&mut o.followed);
            if !s.base.range.is_empty() {
                s.base.range = f(&s.base.range);
            }
            s.base.shift_error_ranges(&f);
            let alive = |refs: &[String]| -> Vec<bool> { o.file.series.iter().map(|x| !refs[x.values].contains("#REF!")).collect() };
            let before = alive(&s.refs);
            for r in &mut s.refs {
                *r = f(r);
            }
            // The settings of a deleted series do not pass to the next one.
            let gone: Vec<usize> = before.iter().zip(alive(&s.refs)).filter(|(b, _)| **b).enumerate().filter(|(_, (_, a))| !a).map(|(i, _)| i).collect();
            let some_left = gone.len() < before.iter().filter(|b| **b).count();
            if some_left && self.range == s.base.range {
                gone.iter().rev().for_each(|i| s.base.forget_series(*i));
                gone.iter().rev().for_each(|i| self.forget_series(*i));
            }
            self.original = Some(o);
        }
    }

    fn forget_series(&mut self, i: usize) {
        if i < self.series_kinds.len() {
            self.series_kinds.remove(i);
        }
        let next = |s: usize| if s > i { s - 1 } else { s };
        self.secondary_axis_series.retain(|s| *s != i);
        self.secondary_axis_series.iter_mut().for_each(|s| *s = next(*s));
        self.error_bars.retain(|b| b.series != i);
        self.error_bars.iter_mut().for_each(|b| b.series = next(b.series));
        if let Some(f) = &mut self.format {
            f.forget_series(i);
        }
    }

    /// The chart was copied with its sheet: it shows the cells of the copy.
    pub(crate) fn retarget_original(&mut self, from: &str, to: &str) {
        if let Some(o) = &mut self.original {
            let to = format!("{}!", crate::workbook::quote_sheet(to));
            for r in &mut Arc::make_mut(&mut o.followed).refs {
                *r = rename_sheet(r, from, &to);
            }
        }
    }

    /// The chart as it now is counts as the one of the file.
    pub(crate) fn rebase_original(&mut self) {
        let base = Chart { original: None, ..self.clone() };
        if let Some(o) = &mut self.original {
            Arc::make_mut(&mut o.followed).base = base;
        }
    }

    fn kind_of(&self, series: usize) -> ChartKind {
        self.series_kinds.get(series).and_then(|k| *k).unwrap_or(self.kind)
    }

    /// Whether the user changed nothing but the place of the chart.
    fn same_as(&self, base: &Chart) -> bool {
        let c = Chart { id: base.id, sheet: base.sheet, pivot: base.pivot, anchor: base.anchor.clone(), original: None, ..self.clone() };
        c == *base
    }
}

/// `text` with the sheet `old` of its references replaced by `new` (`Name!`),
/// however the file quotes it.
pub(crate) fn rename_sheet(text: &str, old: &str, new: &str) -> String {
    let spellings = [format!("'{}'!", old.replace('\'', "''")), format!("{old}!")];
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut start = true;
    while let Some(c) = text[i..].chars().next() {
        if start {
            if let Some(p) = spellings.iter().find(|p| text.get(i..i + p.len()).is_some_and(|t| t.eq_ignore_ascii_case(p))) {
                out.push_str(new);
                i += p.len();
                start = false;
                continue;
            }
        }
        start = matches!(c, '(' | ',' | ' ' | ':');
        out.push(c);
        i += c.len_utf8();
    }
    out
}

// ---------------------------------------------------------------- the schema

const CHART_SPACE: &[&str] = &["date1904", "lang", "roundedCorners", "AlternateContent", "style", "clrMapOvr", "pivotSource", "protection", "chart", "spPr", "txPr", "externalData", "printSettings", "userShapes", "extLst"];
const CHART: &[&str] = &["title", "autoTitleDeleted", "pivotFmts", "view3D", "floor", "sideWall", "backWall", "plotArea", "legend", "plotVisOnly", "dispBlanksAs", "showDLblsOverMax", "extLst"];
const TITLE: &[&str] = &["tx", "layout", "overlay", "spPr", "txPr", "extLst"];
const LEGEND: &[&str] = &["legendPos", "legendEntry", "layout", "overlay", "spPr", "txPr", "extLst"];
const SCALING: &[&str] = &["logBase", "orientation", "max", "min", "extLst"];
/// `c:catAx`, `c:dateAx`, `c:serAx` and `c:valAx` start alike.
const AXIS: &[&str] = &["axId", "scaling", "delete", "axPos", "majorGridlines", "minorGridlines", "title", "numFmt", "majorTickMark", "minorTickMark", "tickLblPos", "spPr", "txPr", "crossAx", "crosses", "crossesAt", "auto", "lblAlgn", "lblOffset", "crossBetween", "baseTimeUnit", "majorUnit", "majorTimeUnit", "minorUnit", "minorTimeUnit", "dispUnits", "tickLblSkip", "tickMarkSkip", "noMultiLvlLbl", "extLst"];
const AXIS_SHARED: usize = 16;
const LABELS: &[&str] = &["dLbl", "delete", "numFmt", "spPr", "txPr", "dLblPos", "showLegendKey", "showVal", "showCatName", "showSerName", "showPercent", "showBubbleSize", "separator", "showLeaderLines", "leaderLines", "extLst"];
const LABEL_SHOWS: [&str; 6] = ["showLegendKey", "showVal", "showCatName", "showSerName", "showPercent", "showBubbleSize"];
/// A chart group: what comes before and after its series, for every type.
const GROUP: &[&str] = &["barDir", "scatterStyle", "radarStyle", "grouping", "varyColors", "ser", "dLbls", "dropLines", "bubble3D", "bubbleScale", "showNegBubbles", "sizeRepresents", "gapWidth", "gapDepth", "overlap", "shape", "serLines", "hiLowLines", "upDownBars", "marker", "smooth", "firstSliceAng", "holeSize", "axId", "extLst"];

/// What a series of a chart type can hold, in order.
fn series_order(kind: ChartKind) -> &'static [&'static str] {
    match kind {
        ChartKind::Line => &["idx", "order", "tx", "spPr", "marker", "dPt", "dLbls", "trendline", "errBars", "cat", "val", "smooth", "extLst"],
        ChartKind::Scatter => &["idx", "order", "tx", "spPr", "marker", "dPt", "dLbls", "trendline", "errBars", "xVal", "yVal", "smooth", "extLst"],
        ChartKind::Radar => &["idx", "order", "tx", "spPr", "marker", "dPt", "dLbls", "cat", "val", "extLst"],
        ChartKind::Area => &["idx", "order", "tx", "spPr", "pictureOptions", "dPt", "dLbls", "trendline", "errBars", "cat", "val", "extLst"],
        ChartKind::Pie | ChartKind::Doughnut => &["idx", "order", "tx", "spPr", "explosion", "dPt", "dLbls", "cat", "val", "extLst"],
        ChartKind::Bubble => &["idx", "order", "tx", "spPr", "invertIfNegative", "dPt", "dLbls", "trendline", "errBars", "xVal", "yVal", "bubbleSize", "bubble3D", "extLst"],
        _ => &["idx", "order", "tx", "spPr", "invertIfNegative", "pictureOptions", "dPt", "dLbls", "trendline", "errBars", "cat", "val", "shape", "extLst"],
    }
}

/// Where the labels of a type can sit. Excel calls a file with another place corrupt.
fn label_places(kind: ChartKind, stacked: bool, three_d: bool) -> &'static [&'static str] {
    match kind {
        ChartKind::Pie => &["bestFit", "ctr", "inEnd", "outEnd"],
        _ if three_d => &[],
        ChartKind::Column | ChartKind::Bar if stacked => &["ctr", "inBase", "inEnd"],
        ChartKind::Column | ChartKind::Bar => &["ctr", "inBase", "inEnd", "outEnd"],
        ChartKind::Line | ChartKind::Scatter | ChartKind::Bubble => &["b", "ctr", "l", "r", "t"],
        _ => &[],
    }
}

/// Kinds drawn with lines; the others are filled.
fn is_line(kind: ChartKind) -> bool {
    matches!(kind, ChartKind::Line | ChartKind::Scatter | ChartKind::Radar)
}

fn has_axes(kind: ChartKind) -> bool {
    !matches!(kind, ChartKind::Pie | ChartKind::Doughnut)
}

/// Both axes carry values.
fn xy(kind: ChartKind) -> bool {
    matches!(kind, ChartKind::Scatter | ChartKind::Bubble)
}

/// Kinds that read a range the same way.
fn family(kind: ChartKind) -> u8 {
    match kind {
        ChartKind::Scatter => 1,
        ChartKind::Bubble => 2,
        k if k.derived() => 3,
        _ => 0,
    }
}

fn group_kind(g: &El) -> Option<(ChartKind, bool)> {
    let name = g.local();
    let kind = match name {
        "barChart" | "bar3DChart" if g.child_val("barDir").as_deref() == Some("bar") => ChartKind::Bar,
        "barChart" | "bar3DChart" => ChartKind::Column,
        "lineChart" | "line3DChart" => ChartKind::Line,
        "pieChart" | "pie3DChart" => ChartKind::Pie,
        "doughnutChart" => ChartKind::Doughnut,
        "areaChart" | "area3DChart" => ChartKind::Area,
        "scatterChart" => ChartKind::Scatter,
        "radarChart" => ChartKind::Radar,
        "bubbleChart" => ChartKind::Bubble,
        // Its series are lines; the chart's own kind says it is a stock chart.
        "stockChart" => ChartKind::Line,
        _ => return None,
    };
    Some((kind, name.contains("3D")))
}

fn group_stacked(g: &El) -> bool {
    matches!(g.child_val("grouping").as_deref(), Some("stacked" | "percentStacked"))
}

fn ax_ids(g: &El) -> Vec<String> {
    g.els().filter(|e| e.is("axId")).filter_map(|e| e.attr("val")).collect()
}

fn is_axis(e: &El) -> bool {
    matches!(e.local(), "valAx" | "catAx" | "dateAx" | "serAx")
}

// ---------------------------------------------------------------- the document

/// The prefixes of the chart and drawing namespaces in the file.
struct Names {
    c: String,
    a: String,
}

impl Names {
    /// Makes sure both namespaces can be used anywhere in the document.
    /// `None` when the file binds them in a way an edit could break.
    fn of(root: &mut El) -> Option<Names> {
        let c = root.name.strip_suffix("chartSpace")?.to_string();
        let decls = |e: &El| -> Vec<(String, String)> {
            e.attrs
                .iter()
                .filter_map(|(n, v)| if n == "xmlns" { Some((String::new(), v.clone())) } else { n.strip_prefix("xmlns:").map(|p| (p.to_string(), v.clone())) })
                .collect()
        };
        let own = decls(root);
        if !own.iter().any(|(p, u)| *p == c.trim_end_matches(':') && u == C_NS) {
            return None;
        }
        let mut inner = Vec::new();
        root.walk(&mut |e| inner.extend(decls(e)));
        let ours = |u: &str| u == C_NS || u == A_NS;
        if inner.iter().any(|(p, u)| p.is_empty() && ours(u)) {
            return None;
        }
        let all: Vec<_> = own.iter().chain(&inner).collect();
        if all.iter().any(|(p, u)| ours(u) && all.iter().any(|(q, v)| p == q && u != v)) {
            return None;
        }
        let a = match own.iter().chain(&inner).find(|(p, u)| u == A_NS && !p.is_empty()) {
            Some((p, _)) => p.clone(),
            None if all.iter().any(|(p, _)| p == "a") => return None,
            None => "a".to_string(),
        };
        if !own.iter().any(|(p, _)| *p == a) {
            root.attrs.push((format!("xmlns:{a}"), A_NS.to_string()));
        }
        Some(Names { c, a: format!("{a}:") })
    }

    /// CellX writes `c:` and `a:`; the file may use other prefixes.
    fn adapt(&self, e: &mut El) {
        let rename = |e: &mut El| {
            if let Some(n) = e.name.strip_prefix("c:") {
                e.name = format!("{}{n}", self.c);
            } else if let Some(n) = e.name.strip_prefix("a:") {
                e.name = format!("{}{n}", self.a);
            }
        };
        rename(e);
        e.walk_mut(&mut |e| rename(e));
    }

    /// Elements written with `c:` and `a:`.
    fn new(&self, xml: &str) -> Vec<El> {
        let Some((_, mut root)) = parse(&format!("<r>{xml}</r>")) else { return Vec::new() };
        root.els_mut().for_each(|e| self.adapt(e));
        root.kids.into_iter().filter_map(|k| if let Node::El(e) = k { Some(e) } else { None }).collect()
    }

    /// `<c:name val="…"/>`
    fn val(&self, name: &str, val: &str) -> El {
        El { name: format!("{}{name}", self.c), attrs: vec![("val".into(), esc(val))], kids: Vec::new() }
    }

    fn set(&self, parent: &mut El, name: &str, val: &str, order: &[&str]) {
        match parent.child_mut(name) {
            Some(e) => e.set_attr("val", val),
            None => parent.insert(self.val(name, val), order),
        }
    }
}

/// Every element holding a reference: `c:f`, and `c15:f` or `c15:sqref` in extensions.
fn is_ref(e: &El) -> bool {
    matches!(e.local(), "f" | "sqref")
}

/// A reference to one range, with its sheet.
fn span(f: &str) -> Option<Span> {
    let text = format!("={}", f.trim());
    let spans = refs::ref_spans(&text);
    // A name, or a list of areas.
    if spans.len() != 1 || spans[0].start > 1 || spans[0].end < text.len() {
        return None;
    }
    let s = &spans[0];
    Some(Span { sheet: s.sheet.clone()?, r0: s.r0, c0: s.c0, r1: s.r1, c1: s.c1 })
}

#[derive(Clone, Debug, PartialEq)]
struct Span {
    sheet: String,
    r0: i32,
    c0: i32,
    r1: i32,
    c1: i32,
}

impl Span {
    /// (first line, last line, first position, last position): series are lines.
    fn frame(&self, in_rows: bool) -> (i32, i32, i32, i32) {
        if in_rows { (self.r0, self.r1, self.c0, self.c1) } else { (self.c0, self.c1, self.r0, self.r1) }
    }

    fn a1(&self) -> String {
        crate::ooxml::abs_range(&self.sheet, ((self.r0, self.c0), (self.r1, self.c1)))
    }

    /// Cells row by row, whole rows and columns up to the used part of the
    /// sheet; `None` when there are too many to cache.
    fn cells(&self, sheet: u32, cells: &Cells) -> Option<Vec<(i32, i32)>> {
        let (rows, cols) = (self.r0 == 1 && self.r1 == refs::LAST_ROW, self.c0 == 1 && self.c1 == refs::LAST_COL);
        // Finding the used part goes through every cell of the sheet.
        let used = if rows || cols { (cells.used)(sheet) } else { (0, 0) };
        let end = |whole: bool, last: i32, used: i32| if whole { used.max(1) } else { last };
        Span { r1: end(rows, self.r1, used.0), c1: end(cols, self.c1, used.1), ..self.clone() }.list()
    }

    fn list(&self) -> Option<Vec<(i32, i32)>> {
        let n = (self.r1 - self.r0 + 1) as i64 * (self.c1 - self.c0 + 1) as i64;
        (n <= 1_000_000).then(|| (self.r0..=self.r1).flat_map(|r| (self.c0..=self.c1).map(move |c| (r, c))).collect())
    }
}

/// Fills the cache of a `c:numRef`, `c:strRef` or `c:multiLvlStrRef` again
/// from the cells of its reference. The number format stays.
fn refresh(names: &Names, holder: &mut El, cells: &Cells) {
    let Some(at) = holder.child("f").map(|f| f.text()) else { return };
    // The full range behind a filtered one; `f` now has the whole of it.
    holder.remove("extLst");
    let numbers = holder.is("numRef");
    let filled = span(&at).and_then(|s| {
        let sheet = (cells.sheet)(&s.sheet)?;
        Some((sheet, s.cells(sheet, cells)?))
    });
    let Some((sheet, list)) = filled.filter(|_| !holder.is("multiLvlStrRef")) else {
        // Excel fills in a missing cache when it opens the file.
        for cache in ["numCache", "strCache", "multiLvlStrCache"] {
            holder.remove(cache);
        }
        return;
    };
    let mut points = String::new();
    for (i, (r, c)) in list.iter().enumerate() {
        let v = if numbers {
            match (cells.value)(sheet, *r, *c) {
                Scalar::Number(n) => n.to_string(),
                _ => continue,
            }
        } else {
            let t = (cells.text)(sheet, *r, *c);
            if t.is_empty() && list.len() > 1 {
                continue;
            }
            esc(&t)
        };
        points.push_str(&format!(r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#));
    }
    let name = if numbers { "numCache" } else { "strCache" };
    let format = holder.at(&[name, "formatCode"]).map(|f| f.text()).unwrap_or_else(|| "General".into());
    let format = if numbers { format!("<c:formatCode>{}</c:formatCode>", esc(&format)) } else { String::new() };
    let cache = names.new(&format!(r#"<c:{name}>{format}<c:ptCount val="{}"/>{points}</c:{name}>"#, list.len()));
    for c in cache {
        holder.put(c, &["f", "numCache", "strCache", "extLst"]);
    }
}

/// Gives the references of the document their new text, in the order of `refs`.
fn set_refs(names: &Names, root: &mut El, refs: &[String], cells: &Cells) {
    fn go(names: &Names, e: &mut El, next: &mut std::slice::Iter<String>, cells: &Cells) {
        let mut stale = false;
        for k in e.els_mut() {
            if is_ref(k) {
                if let Some(r) = next.next().filter(|r| **r != k.text()) {
                    k.set_text(r);
                    stale = true;
                }
            }
            go(names, k, next, cells);
        }
        if stale && matches!(e.local(), "numRef" | "strRef" | "multiLvlStrRef") {
            let dead = e.child("f").is_some_and(|f| f.text().contains("#REF!"));
            if !dead {
                refresh(names, e, cells);
            }
        }
    }
    go(names, root, &mut refs.iter(), cells);
}

/// Where a series of the file is, and what it is.
#[derive(Clone, Debug)]
struct Place {
    /// Index of its group among the elements of the plot.
    group: usize,
    kind: ChartKind,
    secondary: bool,
    order: usize,
    /// `c:idx`, its name in the file.
    idx: String,
}

fn plot(root: &El) -> Option<&El> {
    root.at(&["chart", "plotArea"])
}

fn plot_mut(root: &mut El) -> Option<&mut El> {
    root.child_mut("chart")?.child_mut("plotArea")
}

/// Ids of the secondary value axes: those crossing at the maximum, as the
/// import (`ooxml::parse_chart`) has it.
fn secondary_ids(plot: &El) -> Vec<String> {
    plot.els().filter(|a| a.is("valAx") && a.child_val("crosses").as_deref() == Some("max")).filter_map(|a| a.child_val("axId")).collect()
}

/// The series the import made the chart of, in its order.
fn places(plot: &El) -> Vec<Place> {
    let secondary = secondary_ids(plot);
    let groups: Vec<&El> = plot.els().collect();
    let Some((first, _)) = groups.iter().find(|g| g.local().ends_with("Chart")).and_then(|g| group_kind(g)) else { return Vec::new() };
    let mut out = Vec::new();
    let mut count = 0;
    for (gi, g) in groups.iter().enumerate() {
        let Some((kind, _)) = group_kind(g) else { continue };
        if (kind == ChartKind::Radar) != (first == ChartKind::Radar) || (kind == ChartKind::Bubble) != (first == ChartKind::Bubble) {
            continue;
        }
        let on_secondary = ax_ids(g).iter().any(|id| secondary.contains(id));
        for s in g.els().filter(|s| s.is("ser")) {
            let order = s.child_val("order").and_then(|v| v.parse().ok()).unwrap_or(count);
            count += 1;
            if values_ref(s).is_some() {
                out.push(Place { group: gi, kind, secondary: on_secondary, order, idx: s.child_val("idx").unwrap_or_default() });
            }
        }
    }
    out.sort_by_key(|p| p.order);
    out
}

fn values_ref(ser: &El) -> Option<&El> {
    let v = ser.child("val").or_else(|| ser.child("yVal"))?;
    v.child("numRef").or_else(|| v.child("strRef"))?.child("f")
}

fn is_series(e: &El, idx: &str) -> bool {
    e.is("ser") && e.child_val("idx").as_deref() == Some(idx)
}

fn series<'a>(plot: &'a El, idx: &str) -> Option<&'a El> {
    plot.els().flat_map(|g| g.els()).find(|s| is_series(s, idx))
}

/// The cells each series of the file draws.
fn spans(plot: &El, places: &[Place]) -> Vec<Option<Span>> {
    places.iter().map(|p| series(plot, &p.idx).and_then(values_ref).and_then(|f| span(&f.text()))).collect()
}

/// `c:idx` names a series only while no two share it.
fn unique_series(plot: &El) -> bool {
    let mut all: Vec<Option<String>> = plot.els().flat_map(|g| g.els()).filter(|s| s.is("ser")).map(|s| s.child_val("idx")).collect();
    let n = all.len();
    all.sort();
    all.dedup();
    all.len() == n && all.iter().all(|i| i.is_some())
}

/// Which series of the file each series of the chart is: the one over the
/// same line of cells, else the one in the same place, else (when the range
/// was changed) one that is left.
fn match_series(file: &[Option<Span>], data: &ChartData, in_rows: bool, changed: bool) -> Vec<Option<usize>> {
    let mut used = vec![false; file.len()];
    let line = |s: &Span| {
        let f = s.frame(in_rows);
        (f.0 == f.1).then_some(f.0)
    };
    let mut out: Vec<Option<usize>> = data
        .series
        .iter()
        .map(|s| {
            let cell = s.values_ref.0;
            let mine = if in_rows { cell.0 } else { cell.1 };
            let i = file.iter().enumerate().position(|(i, f)| !used[i] && f.as_ref().and_then(line) == Some(mine))?;
            used[i] = true;
            Some(i)
        })
        .collect();
    for (j, slot) in out.iter_mut().enumerate() {
        if slot.is_none() && used.get(j) == Some(&false) {
            used[j] = true;
            *slot = Some(j);
        }
    }
    if changed {
        for slot in out.iter_mut().filter(|s| s.is_none()) {
            if let Some(i) = used.iter().position(|u| !u) {
                used[i] = true;
                *slot = Some(i);
            }
        }
    }
    out
}

/// Whether the chart shows other cells than the file's would, or reads them another way.
fn source_changed(c: &Chart, b: &Chart) -> bool {
    c.range != b.range || c.series_in_rows != b.series_in_rows || family(c.kind) != family(b.kind)
}

/// Secondary series count only while there is a primary one.
fn on_secondary(c: &Chart, count: usize, series: usize) -> bool {
    c.secondary_axis_series.contains(&series) && (0..count).any(|i| !c.secondary_axis_series.contains(&i))
}

// ---------------------------------------------------------------- writing

/// The chart part to write: the file's own, changed where the chart was.
/// `None` when it cannot be; CellX then writes its own chart.
pub(crate) fn patched(c: &Chart, o: &ChartOriginal, ch: &ChartXml, cells: &Cells) -> Option<String> {
    let b = &o.followed.base;
    // Turning a chart into a stock chart, or out of one, rewrites the plot.
    let derived = c.kind.derived() || b.kind.derived() || (c.kind != b.kind && (c.kind.stock() || b.kind.stock()));
    let moved = ch.data.pivot.as_ref().is_some_and(|p| p.rewritten) && !same_cells(&o.file.xml, ch);
    if !derived && !moved && o.followed.refs == o.file.refs && c.same_as(b) {
        return Some(o.file.xml.clone());
    }
    // A stock chart that lost a series cannot stay one.
    if c.kind.stock_series().is_some_and(|n| n != ch.data.series.len()) {
        return None;
    }
    let (prolog, mut root) = parse(&o.file.xml)?;
    let names = Names::of(&mut root)?;
    // Other ends of the same range: every reference moves with them, also
    // those CellX does not know (levels of categories).
    let refs = o.refs_for(c, cells).filter(|_| !moved).filter(|r| c.range == b.range || o.data_of(c, r, cells).is_some());
    let rebuild = refs.is_none();
    set_refs(&names, &mut root, refs.as_deref().unwrap_or(&o.followed.refs), cells);
    let (_, mut own) = parse(&crate::ooxml::plain_chart_xml(ch))?;
    names.adapt(&mut own);
    let numbered = if derived {
        replace_plot(&names, &mut root, own.clone(), c, b)?;
        format::numbered_own(ch)
    } else {
        drop_dead_series(plot_mut(&mut root)?);
        let edit = Edit { names: &names, c, b, ch, cells, own: &own };
        let points = |i: usize| ch.data.series.get(i).map_or(0, |s| s.values.len());
        edit.apply(&mut root, rebuild)?.into_iter().map(|s| format::Numbered { points: points(s.now), idx: s.idx, now: s.now }).collect()
    };
    let chart = root.child_mut("chart")?;
    if c.title != b.title || (derived && !ch.data.title.is_empty() && chart.child("title").is_none()) {
        set_title(&names, chart, CHART, &ch.data.title, own.at(&["chart", "title"]));
        names.set(chart, "autoTitleDeleted", if ch.data.title.is_empty() { "1" } else { "0" }, CHART);
    }
    if c.show_hidden != b.show_hidden {
        names.set(chart, "plotVisOnly", if c.show_hidden { "0" } else { "1" }, CHART);
    }
    format::apply(&names, &mut root, &own, ch, &numbered);
    let mut out = prolog;
    root.write(&mut out);
    // Never write a part that is not XML.
    roxmltree::Document::parse(&out).ok()?;
    Some(out)
}

/// Whether the part `xml` shows the cells a pivot chart now has.
fn same_cells(xml: &str, ch: &ChartXml) -> bool {
    let cells = |xml: &str| -> Option<Vec<Option<String>>> {
        let (_, root) = parse(xml)?;
        let plot = plot(&root)?;
        let of = |p: &Place| {
            let s = series(plot, &p.idx);
            ["tx", "cat", "val"].map(|part| s.and_then(|s| s.child(part)?.els().next()?.child("f")).map(|f| f.text()))
        };
        Some(places(plot).iter().flat_map(of).collect())
    };
    let own = cells(&crate::ooxml::chart_xml(ch));
    own.is_some() && cells(xml) == own
}

/// The pivot table a chart part names: `[Book1.xlsx]Sheet1!PivotTable1`.
pub(crate) fn pivot_source(xml: &str) -> Option<String> {
    if !xml.contains("pivotSource") {
        return None;
    }
    let (_, root) = parse(xml)?;
    root.at(&["pivotSource", "name"]).map(|n| n.text())
}

/// Gives a chart part the pivot table it names (`Sheet1!피벗 테이블1`). Without
/// one it becomes an ordinary chart: CellX writes the pivot tables of a file
/// again, with names of their own or as plain cells, and Excel must not look
/// for a table that is not there.
pub(crate) fn set_pivot_source(xml: String, name: Option<&str>) -> String {
    if name.is_none() && !xml.contains("pivotSource") {
        return xml;
    }
    let Some((prolog, mut root)) = parse(&xml) else { return xml };
    match name {
        Some(name) => {
            let old = root.at(&["pivotSource", "name"]).map(|n| n.text());
            // The name of the book, as the file has it.
            let book = old.as_ref().and_then(|t| Some(&t[..=t.find(']')?])).unwrap_or("[]");
            let new = format!("{book}{name}");
            if old.as_ref() == Some(&new) {
                return xml;
            }
            let c = root.name.strip_suffix("chartSpace").unwrap_or("c:").to_string();
            let source = root.child_mut("pivotSource").and_then(|s| s.child_mut("name"));
            if let Some(n) = source {
                n.set_text(&new);
            } else {
                let el = |name: &str| El { name: format!("{c}{name}"), attrs: Vec::new(), kids: Vec::new() };
                let (mut source, mut name, mut fmt) = (el("pivotSource"), el("name"), el("fmtId"));
                name.set_text(&new);
                fmt.set_attr("val", "0");
                source.kids = vec![Node::El(name), Node::El(fmt)];
                root.put(source, CHART_SPACE);
            }
        }
        None => {
            root.remove("pivotSource");
            if let Some(chart) = root.child_mut("chart") {
                chart.remove("pivotFmts");
            }
            // `c14:pivotOptions`: the field buttons.
            if let Some(list) = root.child_mut("extLst") {
                list.retain_els(|e| e.child("pivotOptions").is_none());
                if list.els().next().is_none() {
                    root.remove("extLst");
                }
            }
        }
    }
    let mut out = prolog;
    root.write(&mut out);
    if roxmltree::Document::parse(&out).is_ok() { out } else { xml }
}

/// Rows or columns holding a series were deleted: the series goes too.
fn drop_dead_series(plot: &mut El) {
    let dead = |e: &El| {
        let mut found = false;
        e.walk(&mut |x| found |= x.is("f") && x.text().contains("#REF!"));
        found
    };
    let mut left = 0;
    plot.walk(&mut |e| left += usize::from(e.is("ser") && values_ref(e).is_some_and(|f| !f.text().contains("#REF!"))));
    for g in plot.els_mut().filter(|g| g.local().ends_with("Chart")) {
        if left > 0 {
            g.retain_els(|s| !(s.is("ser") && values_ref(s).is_some_and(|f| f.text().contains("#REF!"))));
        }
        for s in g.els_mut().filter(|s| s.is("ser")) {
            s.retain_els(|p| !(matches!(p.local(), "tx" | "cat" | "xVal" | "errBars") && dead(p)));
        }
    }
    if left > 0 {
        remove_unused(plot);
    }
}

/// Groups without series, and axes no group uses.
fn remove_unused(plot: &mut El) {
    plot.retain_els(|g| !g.local().ends_with("Chart") || g.child("ser").is_some());
    let used: Vec<String> = plot.els().filter(|g| g.local().ends_with("Chart")).flat_map(ax_ids).collect();
    plot.retain_els(|a| !is_axis(a) || a.child_val("axId").is_some_and(|id| used.contains(&id)));
}

/// `title` of a chart or an axis, with the text changed and its formatting kept.
fn set_title(names: &Names, parent: &mut El, order: &[&str], text: &str, own: Option<&El>) {
    if text.is_empty() {
        parent.remove("title");
        return;
    }
    let Some(t) = parent.child_mut("title") else {
        if let Some(own) = own {
            parent.insert(own.clone(), order);
        }
        return;
    };
    // The text of a cell or none at all: its formatting is in `c:txPr`.
    let body = t.at(&["tx", "rich"]).or_else(|| t.child("txPr")).cloned();
    let Some(mut rich) = body.or_else(|| own.and_then(|o| o.at(&["tx", "rich"])).cloned()) else { return };
    rich.name = format!("{}rich", names.c);
    let para = rich.els().find(|p| p.is("p"));
    let ppr = para.and_then(|p| p.child("pPr")).cloned();
    let run = para.and_then(|p| p.els().find(|r| matches!(r.local(), "r" | "fld"))).and_then(|r| r.child("rPr")).cloned();
    let rpr = run.or_else(|| ppr.as_ref().and_then(|p| p.child("defRPr")).cloned()).or_else(|| para.and_then(|p| p.child("endParaRPr")).cloned());
    rich.remove("p");
    let el = |name: &str, kids: Vec<El>| El { name: format!("{}{name}", names.a), attrs: Vec::new(), kids: kids.into_iter().map(Node::El).collect() };
    let mut words = el("t", Vec::new());
    words.set_text(text);
    let rpr = rpr.map(|r| El { name: format!("{}rPr", names.a), ..r });
    let run = el("r", rpr.into_iter().chain([words]).collect());
    rich.kids.push(Node::El(el("p", ppr.into_iter().chain([run]).collect())));
    t.remove("txPr");
    t.put(El { name: format!("{}tx", names.c), attrs: Vec::new(), kids: vec![Node::El(rich)] }, TITLE);
}

/// Labels put where the type has a place for them.
fn fix_label_places(holder: &mut El, kind: ChartKind, stacked: bool, three_d: bool) {
    let ok = label_places(kind, stacked, three_d);
    let bad = |e: &El| e.is("dLblPos") && !e.attr("val").is_some_and(|v| ok.contains(&v.as_str()));
    if let Some(l) = holder.child_mut("dLbls") {
        l.retain_els(|e| !bad(e));
        l.els_mut().filter(|e| e.is("dLbl")).for_each(|d| d.retain_els(|e| !bad(e)));
    }
}

/// A histogram, waterfall or box plot is worked out by CellX: its plot is
/// written new, in the frame (title, fonts, fills, legend) of the file's chart.
fn replace_plot(names: &Names, root: &mut El, mut own: El, c: &Chart, b: &Chart) -> Option<()> {
    let old = plot(root)?.clone();
    let own_chart = own.child_mut("chart")?;
    let new = own_chart.child_mut("plotArea")?;
    if let Some(sp) = old.child("spPr") {
        // After the axes, as the last formatting of the plot.
        new.remove("spPr");
        new.kids.push(Node::El(sp.clone()));
    }
    for value in [false, true] {
        let role = |a: &&El| is_axis(a) && a.is("valAx") == value;
        let Some(from) = old.els().find(role).cloned() else { continue };
        if let Some(to) = new.els_mut().find(|a| role(&&**a)) {
            for part in ["majorGridlines", "minorGridlines", "spPr", "txPr"] {
                // A funnel has no value axis to draw lines from.
                if value && c.kind == ChartKind::Funnel {
                    continue;
                }
                to.remove(part);
                if let Some(p) = from.child(part) {
                    to.insert(p.clone(), AXIS);
                }
            }
        }
    }
    // The bars of a histogram are the first series.
    if !b.kind.derived() {
        let fill = old.els().filter_map(group_kind_of_first).next();
        let mut bars = new.els_mut().filter(|g| g.local().ends_with("Chart"));
        if let (Some((kind, sp)), Some(g), None) = (fill, bars.next(), bars.next()) {
            let mut series = g.els_mut().filter(|s| s.is("ser"));
            if let (Some(s), None) = (series.next(), series.next()) {
                if let Some(sp) = convert_shape(names, &sp, None, kind, ChartKind::Histogram) {
                    s.put(sp, series_order(ChartKind::Column));
                }
            }
        }
    }
    let new = new.clone();
    let legend = own_chart.child("legend").cloned();
    let chart = root.child_mut("chart")?;
    for gone in ["view3D", "floor", "sideWall", "backWall"] {
        chart.remove(gone);
    }
    let old_legend = chart.child("legend").cloned();
    chart.put(new, CHART);
    chart.remove("legend");
    if let Some(mut l) = legend {
        for part in ["legendPos", "spPr", "txPr"] {
            if let Some(p) = old_legend.as_ref().and_then(|l| l.child(part)) {
                l.put(p.clone(), LEGEND);
            }
        }
        chart.insert(l, CHART);
    }
    // What the chart is made from, for CellX.
    let source = own.child("extLst").cloned();
    let uri = crate::chartkinds::EXT_URI;
    let is_source = |e: &El| e.attr("uri").as_deref() == Some(uri);
    if let Some(l) = root.child_mut("extLst") {
        l.retain_els(|e| !is_source(e));
        if let Some(s) = &source {
            l.kids.extend(s.els().filter(|e| is_source(e)).cloned().map(Node::El));
        }
        if l.els().next().is_none() {
            root.remove("extLst");
        }
    } else if let Some(s) = source {
        root.insert(s, CHART_SPACE);
    }
    Some(())
}

fn group_kind_of_first(g: &El) -> Option<(ChartKind, El)> {
    let (kind, _) = group_kind(g)?;
    Some((kind, g.child("ser")?.child("spPr")?.clone()))
}

/// The color element of a fill: its own, or the first of a gradient.
fn fill_color(holder: &El) -> Option<&El> {
    let solid = holder.child("solidFill").and_then(|f| f.els().next());
    solid.or_else(|| holder.at(&["gradFill", "gsLst", "gs"]).and_then(|f| f.els().next()))
}

/// The shape properties of a series of one type for another: the color of a
/// line becomes the fill and the other way round. `None`: Excel's own colors.
fn convert_shape(names: &Names, sp: &El, marker: Option<&El>, from: ChartKind, to: ChartKind) -> Option<El> {
    if is_line(from) == is_line(to) {
        return Some(sp.clone());
    }
    let color = if is_line(from) {
        sp.child("ln").and_then(fill_color).or_else(|| marker.and_then(|m| m.child("spPr")).and_then(fill_color))
    } else {
        fill_color(sp)
    }?;
    let xml = if is_line(to) { r#"<a:ln w="28575" cap="rnd"><a:solidFill/><a:round/></a:ln>"# } else { "<a:solidFill/>" };
    let mut inner = names.new(xml).into_iter().next()?;
    let holder = if is_line(to) { inner.child_mut("solidFill")? } else { &mut inner };
    holder.kids.push(Node::El(color.clone()));
    let mut out = El { name: sp.name.clone(), attrs: Vec::new(), kids: vec![Node::El(inner)] };
    out.kids.extend(sp.els().filter(|e| e.is("effectLst")).cloned().map(Node::El));
    Some(out)
}

/// A series of one type as a series of another.
fn convert_series(names: &Names, ser: &mut El, from: ChartKind, to: ChartKind, own: Option<&El>) {
    if from == to {
        return;
    }
    let order = series_order(to);
    let marker = ser.child("marker").cloned();
    if let Some(sp) = ser.child("spPr").cloned() {
        ser.remove("spPr");
        if let Some(sp) = convert_shape(names, &sp, marker.as_ref(), from, to) {
            ser.insert(sp, order);
        }
    }
    // Points with a color of their own make sense only on bars, slices and bubbles.
    if is_line(to) || to == ChartKind::Area || is_line(from) {
        ser.remove("dPt");
    }
    for (a, b) in [("cat", "xVal"), ("val", "yVal")] {
        let (a, b) = if xy(to) { (a, b) } else { (b, a) };
        if let Some(e) = ser.child_mut(a) {
            e.name = format!("{}{b}", names.c);
        }
    }
    let pie = |k| matches!(k, ChartKind::Pie | ChartKind::Doughnut);
    if let Some(l) = ser.child_mut("dLbls") {
        l.remove("extLst");
        l.remove("dLbl");
        if pie(from) && !pie(to) {
            l.remove("showLeaderLines");
            l.remove("leaderLines");
            let had_percent = matches!(l.child_val("showPercent").as_deref(), Some("1" | "true"));
            if let Some(p) = l.child_mut("showPercent") {
                p.set_attr("val", "0");
            }
            // Shares mean nothing elsewhere; the labels stay, with the values.
            if !LABEL_SHOWS.iter().any(|s| matches!(l.child_val(s).as_deref(), Some("1" | "true"))) && had_percent {
                if let Some(v) = l.child_mut("showVal") {
                    v.set_attr("val", "1");
                }
            }
        }
    }
    if let Some(x) = ser.child_mut("extLst") {
        x.retain_els(|e| e.attr("uri").as_deref() == Some(UNIQUE_ID));
        if x.els().next().is_none() {
            ser.remove("extLst");
        }
    }
    // Only scatter, bubble and area series say the direction of error bars.
    let directed = |k| xy(k) || k == ChartKind::Area;
    if !directed(to) || !directed(from) || (xy(from) && !xy(to)) {
        ser.retain_els(|e| !(e.is("errBars") && e.child_val("errDir").as_deref() == Some("x")));
        for e in ser.els_mut().filter(|e| e.is("errBars")) {
            e.remove("errDir");
            if directed(to) {
                e.kids.insert(0, Node::El(names.val("errDir", "y")));
            }
        }
    }
    // Drops what the type does not have, and puts the rest in its order.
    let mut parts: Vec<El> = std::mem::take(&mut ser.kids).into_iter().filter_map(|k| if let Node::El(e) = k { Some(e) } else { None }).collect();
    // What a new series of the type has: no markers on a line, for example.
    for e in own.into_iter().flat_map(|o| o.els()) {
        if matches!(e.local(), "marker" | "smooth" | "invertIfNegative" | "bubble3D" | "bubbleSize") && !parts.iter().any(|p| p.local() == e.local()) {
            parts.push(e.clone());
        }
    }
    for p in parts {
        if order.contains(&p.local()) {
            ser.insert(p, order);
        }
    }
}

/// An axis for categories or for values, with its shared formatting kept.
fn convert_axis(names: &Names, ax: &mut El, values: bool) {
    if ax.is("valAx") == values {
        return;
    }
    ax.name = format!("{}{}", names.c, if values { "valAx" } else { "catAx" });
    ax.retain_els(|e| AXIS[..AXIS_SHARED].contains(&e.local()));
    drop_scale(ax);
    let extra: &[(&str, &str)] = if values { &[("crossBetween", "midCat")] } else { &[("auto", "1"), ("lblAlgn", "ctr"), ("lblOffset", "100"), ("noMultiLvlLbl", "0")] };
    for (n, v) in extra {
        ax.insert(names.val(n, v), AXIS);
    }
}

/// Fixed bounds and steps that belong to other numbers.
fn drop_scale(ax: &mut El) {
    if let Some(s) = ax.child_mut("scaling") {
        s.retain_els(|e| !matches!(e.local(), "min" | "max" | "logBase"));
    }
    if ax.is("valAx") {
        ax.retain_els(|e| !matches!(e.local(), "majorUnit" | "minorUnit"));
    }
}

/// Turns an axis title that ran along a horizontal axis up a vertical one.
fn turn_title(ax: &mut El, vertical: bool) {
    let Some(t) = ax.child_mut("title") else { return };
    let mut turn = |e: &mut El| {
        if e.is("bodyPr") {
            let rot = e.attr("rot");
            match (vertical, rot.as_deref()) {
                (true, None | Some("0")) => {
                    e.set_attr("rot", "-5400000");
                    e.set_attr("vert", "horz");
                }
                (false, Some("-5400000" | "5400000")) => e.set_attr("rot", "0"),
                _ => {}
            }
        }
    };
    t.walk_mut(&mut turn);
}

/// Lays the axes of every group for bars that run across (`bar`) or up.
fn lay(plot: &mut El, bar: bool) {
    let pairs: Vec<Vec<String>> = plot.els().filter(|g| g.local().ends_with("Chart")).map(ax_ids).collect();
    for a in plot.els_mut().filter(|a| is_axis(a)) {
        let Some(id) = a.child_val("axId") else { continue };
        let Some(first) = pairs.iter().find_map(|p| p.iter().take(2).position(|x| *x == id)).map(|i| i == 0) else { continue };
        // The first axis runs along the bottom unless the bars run across.
        let up = first == bar;
        let pos = a.child_val("axPos").unwrap_or_default();
        let pos = match (up, pos.as_str()) {
            (true, "b") => "l",
            (true, "t") => "r",
            (false, "l") => "b",
            (false, "r") => "t",
            _ => continue,
        };
        if let Some(p) = a.child_mut("axPos") {
            p.set_attr("val", pos);
        }
        turn_title(a, up);
    }
}

/// Makes a copy of a series a new one: without what belongs to its points,
/// and in the theme color of its number, as Excel colors a new series.
fn fresh_series(names: &Names, ser: &mut El, j: usize) {
    for part in ["tx", "dPt", "errBars", "extLst"] {
        ser.remove(part);
    }
    if let Some(l) = ser.child_mut("dLbls") {
        l.remove("dLbl");
        l.remove("extLst");
    }
    let main = ser
        .child("spPr")
        .and_then(|sp| fill_color(sp).or_else(|| sp.child("ln").and_then(fill_color)))
        .or_else(|| ser.at(&["marker", "spPr"]).and_then(fill_color));
    let Some(old) = main.map(text_of) else { return };
    let shade = if j % 12 >= 6 { r#"<a:lumMod val="60000"/>"# } else { "" };
    let Some(new) = names.new(&format!(r#"<a:schemeClr val="accent{}">{shade}</a:schemeClr>"#, j % 6 + 1)).pop() else { return };
    let recolor = |e: &mut El| {
        for k in e.els_mut() {
            if text_of(k) == old {
                *k = new.clone();
            }
        }
    };
    for part in ["spPr", "marker", "trendline"] {
        if let Some(p) = ser.child_mut(part) {
            p.walk_mut(&mut |e| recolor(e));
        }
    }
}

fn text_of(e: &El) -> String {
    let mut s = String::new();
    e.write(&mut s);
    s
}

struct Edit<'a> {
    names: &'a Names,
    c: &'a Chart,
    b: &'a Chart,
    ch: &'a ChartXml,
    cells: &'a Cells<'a>,
    /// The chart as CellX would write it, with the prefixes of the file.
    own: &'a El,
}

/// A series of the changed chart.
struct Shown {
    idx: String,
    /// Its number in the chart CellX shows, and in the file.
    now: usize,
    was: Option<usize>,
}

/// A series on its way into its group.
struct Slot {
    ser: El,
    now: usize,
    was: Option<usize>,
    from: ChartKind,
    kind: ChartKind,
    secondary: bool,
    /// The group it came from, and whether it stays there.
    group: usize,
    stays: bool,
}

impl Edit<'_> {
    fn apply(&self, root: &mut El, rebuild: bool) -> Option<Vec<Shown>> {
        let (c, b) = (self.c, self.b);
        let plot = plot_mut(root)?;
        if !unique_series(plot) || places(plot).is_empty() {
            return None;
        }
        let shown = self.regroup(plot, rebuild)?;
        self.groupings(plot);
        for s in &shown {
            self.settings(plot, s, rebuild)?;
        }
        self.axes(plot);
        let flat = !plot.els().any(|g| g.local().contains("3D") || matches!(g.local(), "surfaceChart"));
        let chart = root.child_mut("chart")?;
        if flat {
            for gone in ["view3D", "floor", "sideWall", "backWall"] {
                chart.remove(gone);
            }
        }
        if c.legend != b.legend {
            chart.remove("legend");
            if let (true, Some(l)) = (c.legend, self.own.at(&["chart", "legend"])) {
                chart.insert(l.clone(), CHART);
            }
        } else if let (true, Some(l)) = (rebuild, chart.child_mut("legend")) {
            // Entries hidden by number; the numbers of others may be gone.
            let entries = shown.len() * if c.trendline { 2 } else { 1 };
            if has_axes(c.kind) {
                l.retain_els(|e| !e.is("legendEntry") || e.child_val("idx").and_then(|i| i.parse::<usize>().ok()).is_some_and(|i| i < entries));
            }
        }
        Some(shown)
    }

    /// The series `j` as CellX writes it.
    fn own_series(&self, j: usize) -> Option<&El> {
        plot(self.own).and_then(|p| series(p, &j.to_string()))
    }

    /// Points a series at the cells of the series `own` CellX made of the range.
    fn set_source(&self, ser: &mut El, own: &El, kind: ChartKind) {
        let order = series_order(kind);
        for part in ["tx", "cat", "val", "xVal", "yVal", "bubbleSize"] {
            let Some(new) = own.child(part) else {
                ser.remove(part);
                continue;
            };
            let Some(new_ref) = new.els().find(|e| e.child("f").is_some()) else {
                // A name typed into the chart stays when the cells have none.
                let typed = part == "tx" && ser.child("tx").is_some_and(|t| t.child("strRef").is_none());
                if !typed {
                    ser.put(new.clone(), order);
                }
                continue;
            };
            if self.ch.data.pivot.is_some() {
                // The cells between the subtotals of a pivot, as CellX cached them.
                let mut new = new.clone();
                let format = ser.child(part).and_then(|p| p.at(&["numRef", "numCache", "formatCode"])).map(|f| f.text());
                let cache = new.child_mut("numRef").and_then(|r| r.child_mut("numCache")).and_then(|c| c.child_mut("formatCode"));
                if let (Some(format), Some(code)) = (format, cache) {
                    code.set_text(&format);
                }
                ser.put(new, order);
                continue;
            }
            let text = new_ref.child("f").map(|f| f.text()).unwrap_or_default();
            // Categories that are numbers or dates keep their number format.
            let numbers = || {
                let Some((s, cells)) = span(&text).and_then(|s| Some(((self.cells.sheet)(&s.sheet)?, s.list()?))) else { return false };
                let mut any = false;
                cells.iter().all(|(r, c)| match (self.cells.value)(s, *r, *c) {
                    Scalar::Number(_) => {
                        any = true;
                        true
                    }
                    Scalar::Empty => true,
                    _ => false,
                }) && any
            };
            let old = ser.child_mut(part).and_then(|p| p.els_mut().next());
            match old {
                Some(old) if old.local() == new_ref.local() || (old.is("numRef") && numbers()) => {
                    if let Some(f) = old.child_mut("f") {
                        f.set_text(&text);
                    }
                    refresh(self.names, old, self.cells);
                }
                _ => ser.put(new.clone(), order),
            }
        }
    }

    /// Gives every series its cells, type and axis. A series that keeps its
    /// type and axis stays in its group.
    fn regroup(&self, plot: &mut El, rebuild: bool) -> Option<Vec<Shown>> {
        let (c, b, names) = (self.c, self.b, self.names);
        let count = self.ch.data.series.len();
        let old = places(plot);
        let map = match_series(&spans(plot, &old), &self.ch.data, c.series_in_rows, rebuild);
        // As CellX has it: nothing is secondary without a primary series.
        let any_primary = old.iter().any(|p| !p.secondary);
        let side = |p: &Place| p.secondary && any_primary;
        let ser_of = |i: usize| series(plot, &old[i].idx).cloned();
        let mut slots = Vec::new();
        if rebuild {
            let mut taken: Vec<String> = Vec::new();
            plot.walk(&mut |e| if e.is("ser") { taken.extend(e.child_val("idx")) });
            for (j, was) in map.iter().enumerate().take(count) {
                let (kind, secondary) = (c.kind_of(j), on_secondary(c, count, j));
                // A new series looks like the last one of its type.
                let model = was.or_else(|| old.iter().rposition(|p| p.kind == kind)).unwrap_or(old.len() - 1);
                let mut ser = ser_of(model)?;
                if was.is_none() {
                    fresh_series(names, &mut ser, j);
                    let idx = (j..).map(|n| n.to_string()).find(|n| !taken.contains(n))?;
                    names.set(&mut ser, "idx", &idx, series_order(kind));
                    taken.push(idx);
                }
                let (from, group) = (old[model].kind, old[model].group);
                // The series of a stock chart stay in their places.
                let (kind, secondary) = if c.kind.stock() { (from, side(&old[model])) } else { (kind, secondary) };
                let stays = kind == from && secondary == side(&old[model]);
                slots.push(Slot { ser, now: j, was: *was, from, kind, secondary, group, stays });
            }
        } else {
            for (i, p) in old.iter().enumerate() {
                let j = map.iter().position(|m| *m == Some(i)).unwrap_or(i);
                let kind = if c.kind_of(j) == b.kind_of(j) { p.kind } else { c.kind_of(j) };
                let (was, is) = (on_secondary(b, count, j), on_secondary(c, count, j));
                let secondary = if was == is { side(p) } else { is };
                let stays = kind == p.kind && secondary == side(p);
                slots.push(Slot { ser: ser_of(i)?, now: j, was: Some(i), from: p.kind, kind, secondary, group: p.group, stays });
            }
        }
        let all_stay = slots.iter().all(|s| s.stays);
        let shown = |slots: &[Slot]| -> Option<Vec<Shown>> {
            slots.iter().map(|s| Some(Shown { idx: s.ser.child_val("idx")?, now: s.now, was: s.was })).collect()
        };
        if all_stay && !rebuild {
            return shown(&slots);
        }
        // Column and bar are one type lying another way.
        let bar = |k: ChartKind| matches!(k, ChartKind::Column | ChartKind::Bar);
        let turned = slots.iter().zip(&old).all(|(s, p)| bar(s.kind) && bar(s.from) && s.secondary == side(p) && s.kind == slots[0].kind);
        if turned && !rebuild {
            for g in plot.els_mut().filter(|g| group_kind(g).is_some_and(|(k, _)| bar(k))) {
                names.set(g, "barDir", if slots[0].kind == ChartKind::Bar { "bar" } else { "col" }, GROUP);
            }
            lay(plot, slots[0].kind == ChartKind::Bar);
            return shown(&slots);
        }
        // Types change: series take over their formatting and get their cells.
        for s in &mut slots {
            let own = self.own_series(s.now).or_else(|| self.own_series(0));
            if s.kind != s.from {
                // Labels set for the whole group go with the series.
                let labels = plot.els().nth(s.group).and_then(|g| g.child("dLbls")).cloned();
                if let (None, Some(l)) = (s.ser.child("dLbls"), labels) {
                    s.ser.insert(l, series_order(s.from));
                }
                convert_series(names, &mut s.ser, s.from, s.kind, own);
            }
            // Scatter and bubble charts read the range another way.
            if rebuild || xy(s.kind) != xy(s.from) {
                self.set_source(&mut s.ser, own?, s.kind);
            }
            if rebuild {
                names.set(&mut s.ser, "order", &s.now.to_string(), series_order(s.kind));
            }
        }
        let out = shown(&slots)?;

        // The axes of the primary and of the secondary side.
        let ids_of = |secondary: bool| {
            let p = old.iter().find(|p| side(p) == secondary)?;
            let ids = ax_ids(plot.els().nth(p.group)?);
            (ids.len() >= 2).then(|| [ids[0].clone(), ids[1].clone()])
        };
        let mut axes = [ids_of(false), ids_of(true)];
        let (was_bar, was_radar) = (old[0].kind == ChartKind::Bar, old[0].kind == ChartKind::Radar);

        let mut groups: Vec<El> = plot.els().cloned().collect();
        for g in &mut groups {
            g.retain_els(|s| !(s.is("ser") && old.iter().any(|p| is_series(s, &p.idx))));
        }
        let mut added: Vec<(usize, ChartKind, bool, El)> = Vec::new();
        for s in slots {
            let home = if s.stays { Some(s.group) } else { old.iter().find(|p| p.kind == s.kind && side(p) == s.secondary).map(|p| p.group) };
            if let Some(g) = home {
                groups[g].insert(s.ser, GROUP);
                continue;
            }
            if let Some(a) = added.iter_mut().find(|a| a.1 == s.kind && a.2 == s.secondary) {
                a.3.insert(s.ser, GROUP);
                continue;
            }
            let own = plot_of(self.own, s.kind, s.secondary)?;
            let mut g = own.clone();
            g.remove("ser");
            g.remove("axId");
            if has_axes(s.kind) {
                let pair = &mut axes[usize::from(s.secondary)];
                if pair.is_none() {
                    *pair = Some(self.new_axes(&mut groups, &ax_ids(own))?);
                }
                for id in pair.iter().flatten() {
                    g.insert(names.val("axId", id), GROUP);
                }
            }
            g.insert(s.ser, GROUP);
            added.push((s.group, s.kind, s.secondary, g));
        }
        let new_kinds: Vec<ChartKind> = added.iter().map(|a| a.1).collect();
        added.sort_by_key(|a| a.0);
        for (at, _, _, g) in added.into_iter().rev() {
            groups.insert(at + 1, g);
        }
        // Axes taken over fit the type that now uses them.
        for (secondary, [x, y]) in axes.iter().enumerate().filter_map(|(i, a)| Some((i == 1, a.as_ref()?))) {
            let users: Vec<ChartKind> = groups.iter().filter(|g| g.child("ser").is_some() && ax_ids(g).contains(x)).filter_map(|g| Some(group_kind(g)?.0)).collect();
            let Some(kind) = users.first().copied().filter(|_| users.iter().any(|k| new_kinds.contains(k))) else { continue };
            for a in groups.iter_mut().filter(|a| is_axis(a)) {
                let id = a.child_val("axId").unwrap_or_default();
                if id == *x {
                    convert_axis(names, a, xy(kind));
                    if was_radar && kind != ChartKind::Radar {
                        a.remove("majorGridlines");
                    } else if kind == ChartKind::Radar && !secondary && a.child("majorGridlines").is_none() {
                        a.insert(names.new("<c:majorGridlines/>").pop()?, AXIS);
                    }
                } else if id == *y {
                    convert_axis(names, a, true);
                }
                if (id == *x || id == *y) && a.is("valAx") {
                    if xy(kind) {
                        names.set(a, "crossBetween", "midCat", AXIS);
                    } else if users.iter().any(|k| bar(*k)) {
                        names.set(a, "crossBetween", "between", AXIS);
                    }
                }
                if kind == ChartKind::Radar && (id == *x || id == *y) {
                    a.remove("title");
                }
            }
        }
        plot.kids = groups.into_iter().map(Node::El).collect();
        remove_unused(plot);
        // Series CellX does not show come after those it does.
        let known: Vec<String> = out.iter().map(|s| s.idx.clone()).collect();
        if rebuild {
            let others = plot.els_mut().flat_map(|g| g.els_mut()).filter(|s| s.is("ser") && !s.child_val("idx").is_some_and(|i| known.contains(&i)));
            for (k, s) in others.enumerate() {
                names.set(s, "order", &(count + k).to_string(), &["idx", "order", "tx"]);
            }
        }
        let is_bar = plot.els().find_map(group_kind).is_some_and(|(k, _)| k == ChartKind::Bar);
        if was_bar != is_bar {
            lay(plot, is_bar);
        }
        Some(out)
    }

    /// CellX's axes with the ids `ids`, added to the plot under free ids.
    fn new_axes(&self, groups: &mut Vec<El>, ids: &[String]) -> Option<[String; 2]> {
        let taken: Vec<String> = groups.iter().filter(|a| is_axis(a)).filter_map(|a| a.child_val("axId")).collect();
        let mut pair: Vec<String> = Vec::new();
        for id in ids {
            let mut n: u32 = id.parse().ok()?;
            while taken.contains(&n.to_string()) || pair.contains(&n.to_string()) {
                n += 1;
            }
            pair.push(n.to_string());
        }
        let at = groups.iter().rposition(|e| is_axis(e) || e.local().ends_with("Chart"))? + 1;
        let own: Vec<El> = plot(self.own)?.els().filter(|a| is_axis(a) && a.child_val("axId").is_some_and(|i| ids.contains(&i))).cloned().collect();
        for mut a in own.into_iter().rev() {
            for part in ["axId", "crossAx"] {
                if let Some(e) = a.child_mut(part) {
                    let new = ids.iter().position(|i| Some(i) == e.attr("val").as_ref())?;
                    e.set_attr("val", &pair[new]);
                }
            }
            groups.insert(at, a);
        }
        pair.try_into().ok()
    }

    /// 계열 묶기 of the groups of the chart's own type.
    fn groupings(&self, plot: &mut El) {
        let (c, b, names) = (self.c, self.b, self.names);
        if c.grouping == b.grouping || !c.kind.stackable() {
            return;
        }
        let mut axes = Vec::new();
        for g in plot.els_mut() {
            let Some((kind, three_d)) = group_kind(g).filter(|(k, _)| *k == c.kind) else { continue };
            let bars = matches!(kind, ChartKind::Column | ChartKind::Bar);
            let val = match c.grouping {
                ChartGrouping::Stacked => "stacked",
                ChartGrouping::Percent => "percentStacked",
                ChartGrouping::Clustered if bars => "clustered",
                ChartGrouping::Clustered => "standard",
            };
            names.set(g, "grouping", val, GROUP);
            if bars && !three_d {
                // Stacked bars lie on each other; others stand side by side.
                if c.grouping != ChartGrouping::Clustered {
                    names.set(g, "overlap", "100", GROUP);
                } else if g.child_val("overlap").as_deref() == Some("100") {
                    g.remove("overlap");
                }
            }
            axes.extend(ax_ids(g));
        }
        let percent = c.grouping == ChartGrouping::Percent;
        if percent == (b.grouping == ChartGrouping::Percent) {
            return;
        }
        // The axis counts in hundredths, or no longer does.
        for a in plot.els_mut().filter(|a| a.is("valAx") && a.child_val("axId").is_some_and(|i| axes.contains(&i))) {
            drop_scale(a);
            if let Some(f) = a.child_mut("numFmt").filter(|f| matches!(f.attr("sourceLinked").as_deref(), Some("1" | "true"))) {
                f.set_attr("formatCode", if percent { "0%" } else { "General" });
            }
        }
    }

    /// Labels, trendline and error bars of a series.
    fn settings(&self, plot: &mut El, s: &Shown, rebuild: bool) -> Option<()> {
        let (c, b, names) = (self.c, self.b, self.names);
        let g = plot.els_mut().find(|g| g.els().any(|e| is_series(e, &s.idx)))?;
        let (kind, three_d) = group_kind(g)?;
        let stacked = group_stacked(g);
        let of_group = g.child("dLbls").cloned();
        let regrouped = rebuild || c.kind != b.kind || c.series_kinds != b.series_kinds || c.grouping != b.grouping;
        if c.data_labels != b.data_labels {
            if let Some(l) = g.child_mut("dLbls").filter(|_| !c.data_labels) {
                labels_off(l);
            }
        }
        if regrouped {
            fix_label_places(g, kind, stacked, three_d);
        }
        let ser = g.els_mut().find(|e| is_series(e, &s.idx))?;
        let order = series_order(kind);
        if c.data_labels != b.data_labels {
            if c.data_labels {
                let old = ser.child("dLbls").or(of_group.as_ref()).filter(|l| l.child("delete").is_none()).cloned();
                let labels = match old {
                    Some(mut l) => {
                        names.set(&mut l, "showVal", "1", LABELS);
                        l.els_mut().filter(|d| d.is("dLbl") && d.child("delete").is_none()).for_each(|d| {
                            if let Some(v) = d.child_mut("showVal") {
                                v.set_attr("val", "1");
                            }
                        });
                        l
                    }
                    None => names.new(&crate::ooxml::data_labels_xml(kind, stacked)).pop()?,
                };
                ser.put(labels, order);
            } else if let Some(l) = ser.child_mut("dLbls") {
                labels_off(l);
            }
        }
        if regrouped || c.data_labels != b.data_labels {
            fix_label_places(ser, kind, stacked, three_d);
        }

        let can = kind.trendline() && !stacked && !three_d;
        let had = s.was.is_some_and(|i| b.kind_of(i).trendline()) && b.trendline && b.grouping == ChartGrouping::Clustered;
        if (!c.trendline && b.trendline) || (regrouped && !can) {
            ser.remove("trendline");
        } else if c.trendline && can && !had && ser.child("trendline").is_none() {
            if let Some(mut t) = self.own_series(s.now).and_then(|o| o.child("trendline")).cloned() {
                // In the color of the series.
                let color = ser.child("spPr").and_then(|sp| if is_line(kind) { sp.child("ln").and_then(fill_color) } else { fill_color(sp) }).cloned();
                if let (Some(color), Some(sp)) = (color, t.child_mut("spPr")) {
                    sp.walk_mut(&mut |e| if e.is("solidFill") { e.kids = vec![Node::El(color.clone())] });
                }
                ser.insert(t, order);
            }
        }

        let bars = |c: &Chart, i: Option<usize>| -> Vec<crate::errorbars::ErrorBars> {
            c.error_bars.iter().filter(|e| Some(e.series) == i).map(|e| crate::errorbars::ErrorBars { series: 0, ..e.clone() }).collect()
        };
        let percent = c.grouping == ChartGrouping::Percent && b.grouping != ChartGrouping::Percent && kind == c.kind;
        if bars(c, Some(s.now)) != bars(b, s.was) || percent {
            let old: Vec<El> = ser.els().filter(|e| e.is("errBars")).cloned().collect();
            ser.remove("errBars");
            for mut e in names.new(&crate::errorbars::xml(&self.ch.error_bars, s.now, kind)) {
                let shape = old.iter().find(|o| o.child_val("errDir") == e.child_val("errDir")).or(old.first()).and_then(|o| o.child("spPr"));
                if let (Some(new), Some(sp)) = (shape, e.child_mut("spPr")) {
                    *sp = new.clone();
                }
                ser.insert(e, order);
            }
        }
        Some(())
    }

    /// Titles and secondary bounds.
    fn axes(&self, plot: &mut El) {
        let (c, b, names) = (self.c, self.b, self.names);
        let all = places(plot);
        let ids = |secondary: bool| {
            let p = all.iter().find(|p| p.secondary == secondary).or(if secondary { None } else { all.first() })?;
            Some(ax_ids(plot.els().nth(p.group)?))
        };
        let (primary, secondary) = (ids(false).unwrap_or_default(), ids(true).unwrap_or_default());
        let titles = [(&c.category_axis_title, &b.category_axis_title), (&c.value_axis_title, &b.value_axis_title)];
        for (k, (new, old)) in titles.into_iter().enumerate() {
            // CellX's own axes have the title already.
            let Some(id) = primary.get(k).filter(|_| new != old && c.kind != ChartKind::Radar) else { continue };
            let own_kind = if c.kind.stock() { all.iter().find(|p| !p.secondary).map_or(ChartKind::Line, |p| p.kind) } else { c.kind };
            let own = plot_of(self.own, own_kind, false).and_then(|g| ax_ids(g).get(k).cloned());
            let own = plot_axis(self.own, own).and_then(|a| a.child("title"));
            if let Some(a) = plot.els_mut().find(|a| is_axis(a) && a.child_val("axId").as_ref() == Some(id)) {
                set_title(names, a, AXIS, new, own);
            }
        }
        for (new, old, part) in [(c.secondary_axis_min, b.secondary_axis_min, "min"), (c.secondary_axis_max, b.secondary_axis_max, "max")] {
            if new == old {
                continue;
            }
            let axis = plot.els_mut().find(|a| a.is("valAx") && a.child_val("axId").is_some_and(|i| secondary.contains(&i)));
            let Some(scale) = axis.and_then(|a| a.child_mut("scaling")) else { continue };
            match new.filter(|v| v.is_finite()) {
                Some(v) => names.set(scale, part, &v.to_string(), SCALING),
                None => scale.remove(part),
            }
        }
    }
}

/// The group of CellX's own chart for a type and side.
fn plot_of(own: &El, kind: ChartKind, secondary: bool) -> Option<&El> {
    let p = plot(own)?;
    let ids = secondary_ids(p);
    p.els().find(|g| group_kind(g).is_some_and(|(k, _)| k == kind) && ax_ids(g).iter().any(|i| ids.contains(i)) == secondary)
}

fn plot_axis(own: &El, id: Option<String>) -> Option<&El> {
    let id = id?;
    plot(own)?.els().find(|a| is_axis(a) && a.child_val("axId").as_deref() == Some(&id))
}

/// Shows no labels, but keeps how they look for the next time.
fn labels_off(l: &mut El) {
    l.remove("dLbl");
    l.els_mut().filter(|e| LABEL_SHOWS.contains(&e.local())).for_each(|e| e.set_attr("val", "0"));
    l.walk_mut(&mut |e| {
        if e.is("showDataLabelsRange") {
            e.set_attr("val", "0");
        }
    });
}

// ---------------------------------------------------------------- reading

/// Writes out what an Office 2007 file leaves to its defaults. Programs tell
/// such files (also those of XlsxWriter) by the version in `docProps/app.xml`,
/// which a file CellX saves does not have: LibreOffice then shows labels,
/// smoothed lines and tick marks the chart never had.
pub(crate) fn spell_out_defaults(xml: &str) -> Option<String> {
    let (prolog, mut root) = parse(xml)?;
    let names = Names { c: root.name.strip_suffix("chartSpace")?.to_string(), a: String::new() };
    let missing = |e: &mut El, part: &str, val: &str, order: &[&str]| {
        if e.child(part).is_none() {
            e.insert(names.val(part, val), order);
        }
    };
    root.child_mut("chart")?.child_mut("plotArea")?.walk_mut(&mut |e| match e.local() {
        "dLbls" | "dLbl" if e.child("delete").is_none() => {
            // `c:dLbl` starts with its number, place and text.
            let order: Vec<&str> = ["idx", "layout", "tx"].iter().chain(LABELS).copied().collect();
            LABEL_SHOWS.iter().for_each(|s| missing(e, s, "0", &order));
        }
        "trendline" => {
            let order = ["name", "spPr", "trendlineType", "order", "period", "forward", "backward", "intercept", "dispRSqr", "dispEq", "trendlineLbl", "extLst"];
            missing(e, "dispRSqr", "0", &order);
            missing(e, "dispEq", "0", &order);
        }
        "lineChart" => e.els_mut().filter(|s| s.is("ser")).for_each(|s| missing(s, "smooth", "0", series_order(ChartKind::Line))),
        "scatterChart" => e.els_mut().filter(|s| s.is("ser")).for_each(|s| missing(s, "smooth", "0", series_order(ChartKind::Scatter))),
        "catAx" | "valAx" | "dateAx" | "serAx" => {
            missing(e, "majorTickMark", "out", AXIS);
            missing(e, "minorTickMark", "none", AXIS);
        }
        _ => {}
    });
    let mut out = prolog;
    root.write(&mut out);
    Some(out)
}

type Theme = ironcalc_base::types::Theme;

fn theme_color(theme: &Theme, name: &str) -> Option<String> {
    let c = match name {
        "accent1" => &theme.accent1,
        "accent2" => &theme.accent2,
        "accent3" => &theme.accent3,
        "accent4" => &theme.accent4,
        "accent5" => &theme.accent5,
        "accent6" => &theme.accent6,
        "dk1" | "tx1" => &theme.dk1,
        "lt1" | "bg1" => &theme.lt1,
        "dk2" | "tx2" => &theme.dk2,
        "lt2" | "bg2" => &theme.lt2,
        "hlink" => &theme.hlink,
        "folHlink" => &theme.fol_hlink,
        _ => return None,
    };
    Some(c.trim_start_matches('#').to_string())
}

/// `#RRGGBB` of a color element, with the changes to its brightness.
fn color(e: &El, theme: &Theme) -> Option<String> {
    let base = match e.local() {
        "srgbClr" => e.attr("val")?,
        "schemeClr" => theme_color(theme, &e.attr("val")?)?,
        "sysClr" => e.attr("lastClr")?,
        "prstClr" => match e.attr("val")?.as_str() {
            "black" => "000000",
            "white" => "FFFFFF",
            "red" => "FF0000",
            "green" => "008000",
            "blue" => "0000FF",
            "yellow" => "FFFF00",
            "orange" => "FFA500",
            "gray" | "grey" => "808080",
            _ => return None,
        }
        .to_string(),
        _ => return None,
    };
    if base.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(&base, 16).ok()?;
    let mut rgb = [16, 8, 0].map(|s| ((v >> s) & 0xFF) as f64 / 255.0);
    for m in e.els() {
        let Some(k) = m.attr("val").and_then(|v| v.parse::<f64>().ok()).map(|v| v / 100_000.0) else { continue };
        match m.local() {
            "shade" => rgb = rgb.map(|c| c * k),
            "tint" => rgb = rgb.map(|c| 1.0 - (1.0 - c) * k),
            "lumMod" | "lumOff" => {
                let (hi, lo) = (rgb[0].max(rgb[1]).max(rgb[2]), rgb[0].min(rgb[1]).min(rgb[2]));
                let l = (hi + lo) / 2.0;
                let to = (if m.is("lumMod") { l * k } else { l + k }).clamp(0.0, 1.0);
                // The same hue and saturation at another lightness.
                let room = |l: f64| 1.0 - (2.0 * l - 1.0).abs();
                let scale = if room(l) > 0.0 { room(to) / room(l) } else { 0.0 };
                rgb = rgb.map(|c| (to + (c - l) * scale).clamp(0.0, 1.0));
            }
            _ => {}
        }
    }
    let n = rgb.map(|c| (c * 255.0).round() as u8);
    Some(format!("#{:02X}{:02X}{:02X}", n[0], n[1], n[2]))
}

/// The color of a fill, `none` for no fill, or nothing for the automatic one.
fn paint(holder: &El, theme: &Theme) -> Option<String> {
    if holder.child("noFill").is_some() {
        return Some("none".into());
    }
    color(fill_color(holder)?, theme)
}

fn shape_look(sp: Option<&El>, marker: Option<&El>, theme: &Theme) -> SeriesLook {
    let ln = sp.and_then(|s| s.child("ln"));
    SeriesLook {
        fill: sp.and_then(|s| paint(s, theme)),
        line: ln.and_then(|l| paint(l, theme)),
        line_width: ln.and_then(|l| l.attr("w")).and_then(|w| w.parse::<f64>().ok()).map(|w| (w / 9525.0).clamp(0.0, 40.0)),
        marker: match marker {
            Some(m) if m.child_val("symbol").as_deref() == Some("none") => Some("none".into()),
            Some(m) => m.child("spPr").and_then(|s| paint(s, theme)).filter(|c| c != "none"),
            None => None,
        },
        dash: format::dash_of(ln),
        symbol: format::symbol_of(marker),
        size: marker.and_then(|m| m.child_val("size")).and_then(|v| v.parse().ok()).filter(|_| format::symbol_of(marker).is_some()),
        labels: None,
        points: BTreeMap::new(),
    }
}

/// `values`: the value axis; the other holds categories or X values.
fn axis_look(root: &El, plot: &El, id: Option<&String>, values: bool, theme: &Theme) -> AxisLook {
    let Some(a) = plot.els().find(|a| is_axis(a) && a.child_val("axId").as_ref() == id && id.is_some()) else { return AxisLook::default() };
    let number = |e: Option<&El>, part: &str| e.and_then(|e| e.child_val(part)).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
    let scale = a.child("scaling");
    let (text, title) = format::axis_texts(a, root, theme);
    let look = AxisLook {
        text,
        title,
        reversed: scale.is_some_and(|s| s.child_val("orientation").as_deref() == Some("maxMin")),
        hidden: matches!(a.child("delete"), Some(d) if !matches!(d.attr("val").as_deref(), Some("0" | "false"))) || a.child_val("tickLblPos").as_deref() == Some("none"),
        major_grid: format::grid_look(a, "majorGridlines", values, theme),
        minor_grid: format::grid_look(a, "minorGridlines", false, theme),
        ..AxisLook::default()
    };
    if !a.is("valAx") {
        return look;
    }
    let format = a.child("numFmt").filter(|f| !matches!(f.attr("sourceLinked").as_deref(), Some("1" | "true"))).and_then(|f| f.attr("formatCode"));
    AxisLook {
        min: number(scale, "min"),
        max: number(scale, "max"),
        step: number(Some(a), "majorUnit").filter(|s| *s > 0.0),
        format: format.filter(|f| !f.is_empty() && !f.eq_ignore_ascii_case("general")),
        log: number(scale, "logBase").filter(|b| (2.0..=1000.0).contains(b)),
        ..look
    }
}

/// Keeps the chart part of a file with the chart made from it.
pub(crate) fn keep(chart: &Chart, xml: String, parts: Vec<RelatedPart>, frame: Frame, theme: &Theme) -> Option<ChartOriginal> {
    let (_, root) = parse(&xml)?;
    let plot = plot(&root)?;
    let mut refs = Vec::new();
    let mut at: Vec<*const El> = Vec::new();
    root.walk(&mut |e| {
        if is_ref(e) {
            refs.push(e.text());
            at.push(e);
        }
    });
    let index = |f: Option<&El>| f.and_then(|f| at.iter().position(|p| std::ptr::eq(*p, f)));
    let all = places(plot);
    let series = all
        .iter()
        .map(|p| {
            let s = plot.els().nth(p.group).and_then(|g| g.els().find(|s| is_series(s, &p.idx)));
            let mut look = s.map(|s| shape_look(s.child("spPr"), s.child("marker"), theme)).unwrap_or_default();
            for d in s.into_iter().flat_map(|s| s.els()).filter(|d| d.is("dPt")) {
                let own = shape_look(d.child("spPr"), d.child("marker"), theme);
                if let Some(i) = d.child_val("idx").and_then(|i| i.parse().ok()).filter(|_| own != SeriesLook::default()) {
                    look.points.insert(i, own);
                }
            }
            let part = |names: [&str; 2]| index(s.and_then(|s| names.iter().find_map(|n| s.child(n))).and_then(|p| p.els().find_map(|r| r.child("f"))));
            Some(FileSeries {
                name: part(["tx", "tx"]),
                typed_name: s.and_then(|s| s.at(&["tx", "v"])).map(|v| v.text()),
                categories: part(["cat", "xVal"]),
                values: index(s.and_then(values_ref))?,
                sizes: part(["bubbleSize", "bubbleSize"]),
                look,
                labels: s.and_then(|s| format::label_look(s, plot.els().nth(p.group)?, &root, theme)),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let axes = all.iter().find(|p| !p.secondary).or(all.first()).and_then(|p| plot.els().nth(p.group)).map(ax_ids).unwrap_or_default();
    let (x_axis, value_axis) = (axis_look(&root, plot, axes.first(), false, theme), axis_look(&root, plot, axes.get(1), true, theme));
    let (gap_width, overlap) = format::gaps(plot);
    let title_ref = index(root.at(&["chart", "title", "tx", "strRef", "f"]));
    let base = Chart { original: None, ..chart.clone() };
    Some(ChartOriginal {
        followed: Arc::new(Followed { base, refs: refs.clone() }),
        file: Arc::new(ChartFile { xml, parts, frame, refs, series, title_ref, value_axis, x_axis, gap_width, overlap, outer: format::outer_look(&root, theme), plot_area: format::area_look(Some(plot), theme) }),
    })
}

impl ChartOriginal {
    /// The references of the file for the range the chart now has, while it is
    /// the file's own or one that only ends elsewhere.
    fn refs_for(&self, c: &Chart, cells: &Cells) -> Option<Vec<String>> {
        let (b, refs) = (&self.followed.base, &self.followed.refs);
        if family(c.kind) != family(b.kind) || c.kind.derived() || c.series_in_rows != b.series_in_rows {
            return None;
        }
        if c.range == b.range {
            return Some(refs.clone());
        }
        let whole = |r: &str| {
            let (sheet, r0, c0, r1, c1) = parse_range(r)?;
            Some((sheet, Span { sheet: String::new(), r0, c0, r1, c1 }.frame(c.series_in_rows)))
        };
        let ((s0, old), (s1, new)) = (whole(&b.range)?, whole(&c.range)?);
        if s0 != s1 || (old.0, old.1, old.2) != (new.0, new.1, new.2) {
            return None;
        }
        let data = (cells.sheet)(&span(&refs[self.file.series.first()?.values])?.sheet)?;
        // Cut to the used part of the sheet, as any range of a chart.
        let used = (cells.used)(data);
        let end = new.3.min(if c.series_in_rows { used.1 } else { used.0 }).max(new.2);
        let moved = |r: &String| -> String {
            let Some(s) = span(r).filter(|s| (cells.sheet)(&s.sheet) == Some(data)) else { return r.clone() };
            let f = s.frame(c.series_in_rows);
            if f.0 < old.0 || f.1 > old.1 || f.2 < old.2 || f.3 != old.3 || f.2 > end {
                return r.clone();
            }
            if c.series_in_rows { Span { c1: end, ..s }.a1() } else { Span { r1: end, ..s }.a1() }
        };
        Some(refs.iter().map(moved).collect())
    }

    /// What the references `refs` of the file show, series by series: also
    /// ranges with gaps, and dates as categories, which CellX's own reading of
    /// a range would take for a series. `None` when they are no plain ranges
    /// of one sheet.
    fn data_of(&self, c: &Chart, refs: &[String], cells: &Cells) -> Option<ChartData> {
        let alive: Vec<&FileSeries> = self.file.series.iter().filter(|s| !refs[s.values].contains("#REF!")).collect();
        let at = |i: Option<usize>| i.and_then(|i| span(&refs[i]));
        let sheet_name = at(Some(alive.first()?.values))?.sheet;
        let sheet = (cells.sheet)(&sheet_name)?;
        let line = |s: &Span| {
            let f = s.frame(c.series_in_rows);
            (f.0 == f.1 && (cells.sheet)(&s.sheet) == Some(sheet)).then_some(((s.r0, s.c0), (s.r1, s.c1)))
        };
        let list = |s: &Span| s.cells(sheet, cells);
        let numbers = |s: &Span| -> Option<Vec<Option<f64>>> {
            Some(list(s)?.into_iter().map(|(r, col)| if let Scalar::Number(n) = (cells.value)(sheet, r, col) { Some(n) } else { None }).collect())
        };
        let mut series = Vec::new();
        for (j, s) in alive.iter().enumerate() {
            let values = at(Some(s.values))?;
            let values_ref = line(&values)?;
            let name_at = at(s.name).filter(|n| (cells.sheet)(&n.sheet) == Some(sheet) && n.r0 == n.r1 && n.c0 == n.c1);
            let sizes = match at(s.sizes) {
                Some(z) => Some((numbers(&z)?, line(&z)?)),
                None => None,
            };
            let values = numbers(&values)?;
            series.push(Series {
                name: match (&name_at, &s.typed_name) {
                    (Some(n), _) => (cells.text)(sheet, n.r0, n.c0),
                    (None, Some(t)) => t.clone(),
                    _ => format!("계열{}", j + 1),
                },
                name_ref: name_at.map(|n| (n.r0, n.c0)),
                sizes: match &sizes {
                    Some((z, _)) => z.clone(),
                    None if c.kind == ChartKind::Bubble => vec![Some(1.0); values.len()],
                    None => Vec::new(),
                },
                sizes_ref: sizes.map(|z| z.1),
                values,
                values_ref,
            });
        }
        let points = series.iter().map(|s| s.values.len()).max().unwrap_or(0);
        // The innermost of several levels of categories.
        let cats = alive.iter().find_map(|s| at(s.categories)).filter(|s| (cells.sheet)(&s.sheet) == Some(sheet)).map(|s| {
            let f = s.frame(c.series_in_rows);
            if c.series_in_rows { Span { r0: f.1, ..s } } else { Span { c0: f.1, ..s } }
        });
        let mut categories: Vec<String> = match &cats {
            Some(s) => list(s)?.into_iter().map(|(r, col)| (cells.text)(sheet, r, col)).collect(),
            None => Vec::new(),
        };
        categories.truncate(points);
        for i in categories.len()..points {
            categories.push(if cats.is_none() { (i + 1).to_string() } else { String::new() });
        }
        let x_values = match cats.as_ref().filter(|_| xy(c.kind)) {
            Some(s) => {
                let text = c.kind == ChartKind::Bubble && list(s)?.iter().any(|(r, col)| matches!((cells.value)(sheet, *r, *col), Scalar::Text(_) | Scalar::Bool(_)));
                let mut x = numbers(s)?;
                x.resize(points, None);
                (!text).then_some(x)
            }
            None => None,
        };
        let title = match (&c.title, series.as_slice()) {
            (t, _) if !t.is_empty() => t.clone(),
            (_, [only]) if only.name_ref.is_some() || self.file.series[0].typed_name.is_some() => only.name.clone(),
            _ => String::new(),
        };
        let first_point = usize::from(series.iter().any(|s| s.name_ref.is_some()));
        Some(ChartData {
            title,
            categories,
            x_values,
            categories_ref: cats.as_ref().map(|s| ((s.r0, s.c0), (s.r1, s.c1))),
            series,
            sheet,
            hidden_series: Vec::new(),
            hidden_points: Vec::new(),
            first_point,
            waterfall: None,
            boxes: None,
            error_bars: Vec::new(),
            tree: None,
            note: None,
            look: None,
            pivot: None,
            theme: Vec::new(),
        })
    }

    /// The data of the chart as the file names it, while that still holds.
    pub(crate) fn data(&self, c: &Chart, cells: &Cells) -> Option<ChartData> {
        self.data_of(c, &self.refs_for(c, cells)?, cells)
    }

    /// Whether the file says that the first line of the range holds the
    /// categories, and the first cell of every line its name.
    pub(crate) fn headers(&self, c: &Chart) -> (bool, bool) {
        let (b, refs) = (&self.followed.base, &self.followed.refs);
        let corner = |r: &str| parse_range(r).map(|(s, r0, c0, ..)| (s, r0, c0));
        if b.kind.derived() || c.series_in_rows != b.series_in_rows || corner(&b.range).is_none() || corner(&b.range) != corner(&c.range) {
            return (false, false);
        }
        let (_, r0, c0) = corner(&c.range).unwrap_or_default();
        let (line, pos) = if c.series_in_rows { (r0, c0) } else { (c0, r0) };
        let at = |i: Option<usize>| i.and_then(|i| span(&refs[i])).map(|s| s.frame(c.series_in_rows));
        let all = &self.file.series;
        (all.iter().any(|s| at(s.categories).is_some_and(|f| f.0 == line)), all.iter().any(|s| at(s.name).is_some_and(|f| f.2 == pos)))
    }

    /// The formatting of the file for the chart as it now is.
    pub(crate) fn look(&self, c: &Chart, data: &ChartData) -> Option<ChartLook> {
        let b = &self.followed.base;
        let mut outer = self.file.outer.clone();
        if !b.legend {
            // A legend turned on since is CellX's.
            (outer.legend_position, outer.legend) = Default::default();
        }
        if c.kind.derived() || b.kind.derived() {
            return outer.drawn();
        }
        // Without the series whose cells were deleted.
        let alive: Vec<&FileSeries> = self.file.series.iter().filter(|s| !self.followed.refs[s.values].contains("#REF!")).collect();
        let spans: Vec<Option<Span>> = alive.iter().map(|s| span(&self.followed.refs[s.values])).collect();
        let changed = source_changed(c, b);
        let series = match_series(&spans, data, c.series_in_rows, changed)
            .into_iter()
            .enumerate()
            .map(|(j, i)| {
                let mut look = alive.get(i?)?.look.clone();
                let (from, to) = (b.kind_of(i?), c.kind_of(j));
                if from != to && (is_line(from) || is_line(to) || to == ChartKind::Area) {
                    look.points.clear();
                }
                if is_line(from) != is_line(to) {
                    // As `convert_shape` saves it.
                    let seen = |c: &Option<String>| c.clone().filter(|c| c != "none");
                    look = if is_line(from) {
                        SeriesLook { fill: seen(&look.line).or(seen(&look.marker)), ..SeriesLook::default() }
                    } else {
                        SeriesLook { line: seen(&look.fill), ..SeriesLook::default() }
                    };
                }
                look.labels = alive[i?].labels.clone().and_then(|mut l| {
                    if c.data_labels != b.data_labels {
                        l.value = true;
                    }
                    if l.percent && !matches!(to, ChartKind::Pie | ChartKind::Doughnut) {
                        l.percent = false;
                        l.value |= !l.shown();
                    }
                    let stacked = c.grouping != ChartGrouping::Clustered && c.kind.stackable() && to == c.kind;
                    l.position = l.position.filter(|p| label_places(to, stacked, false).contains(&p.as_str()));
                    (l.shown() && (c.data_labels || !b.data_labels)).then_some(l)
                });
                (look != SeriesLook::default()).then_some(look)
            })
            .collect();
        let percent = |c: &Chart| c.grouping == ChartGrouping::Percent && c.kind.stackable();
        let axis = |of_file: &AxisLook, scale: bool, log: bool| {
            let mut a = of_file.clone();
            if !scale {
                a = AxisLook { min: None, max: None, step: None, format: None, log: None, ..a };
            } else if a.log.is_some() && !log {
                // A logarithmic axis that is not drawn as one; its bounds would mislead.
                a = AxisLook { min: None, max: None, step: None, log: None, ..a };
            }
            a.reversed &= format::reversible(c.kind);
            a
        };
        // The spokes of a radar are always drawn.
        let spokes = |a: AxisLook| if c.kind == ChartKind::Radar { AxisLook { text: a.text, ..AxisLook::default() } } else { a };
        let axes = has_axes(c.kind) && has_axes(b.kind);
        let same_x = axes && xy(c.kind) == xy(b.kind);
        let look = ChartLook {
            series,
            value_axis: if axes { axis(&self.file.value_axis, percent(c) == percent(b), format::log_kind(c.kind)) } else { AxisLook::default() },
            x_axis: if same_x { spokes(axis(&self.file.x_axis, xy(c.kind), format::log_kind(c.kind))) } else { AxisLook::default() },
            gap_width: self.file.gap_width.filter(|_| format::bars(b.kind) && format::bars(c.kind)),
            overlap: self.file.overlap.filter(|_| format::bars(b.kind) && format::bars(c.kind) && c.grouping == b.grouping),
            plot_area: self.file.plot_area.clone(),
            ..outer
        };
        look.drawn()
    }

    /// The cell the title shows, while the user has not typed another title.
    pub(crate) fn title_cell(&self, c: &Chart) -> Option<(String, i32, i32)> {
        if c.title != self.followed.base.title {
            return None;
        }
        let s = span(self.followed.refs.get(self.file.title_ref?)?)?;
        Some((s.sheet, s.r0, s.c0))
    }
}

#[cfg(test)]
#[path = "chartkeep_tests.rs"]
pub(crate) mod tests;
