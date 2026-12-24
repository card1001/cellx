//! 차트 서식: the formatting the user gave a chart in CellX.
//!
//! What is true where:
//! - A chart from an xlsx file has its formatting in the file's own XML, which
//!   `ChartOriginal` keeps. That XML is the source of truth, and nothing of it
//!   is copied into the chart.
//! - `Chart::format` holds only what the user set since then, on top of the
//!   XML. A setting that is absent leaves the file (or CellX's default) alone;
//!   `Set::Auto` takes the file's own setting away.
//! - Drawing joins the two (`ChartFormat::over`) into the `ChartLook` the app
//!   gets, and saving writes the settings into the XML (`apply`). A `.cellx`
//!   holds its charts as xlsx, so after opening it again everything is in the
//!   XML and `Chart::format` is empty.
//! - Histograms and the other derived kinds are made anew from CellX's own
//!   extension of the file, so their settings stay there (`ChartSource`), and
//!   a treemap has them in its own part of the `.cellx`.

use super::*;
use crate::error::{CellxError, Result};

/// A setting: a value, or the automatic one in place of the file's.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Set<T> {
    Auto,
    #[serde(untagged)]
    To(T),
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// Structures whose fields may all be absent.
macro_rules! settings {
    ($(#[$doc:meta])* $name:ident { $($(#[$fdoc:meta])* $field:ident: $t:ty,)* }) => {
        $(#[$doc])*
        #[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
        pub struct $name {
            $($(#[$fdoc])* #[serde(default, skip_serializing_if = "is_default")] pub $field: $t,)*
        }
    };
}

settings! {
    /// A series, or one of its points. Colors are `none`, `#RRGGBB` or a theme
    /// color, as it is (`accent1`), lighter (`accent1+40`) or darker (`accent1-25`).
    SeriesFormat {
        /// Of the markers in kinds drawn with lines.
        fill: Option<Set<String>>,
        /// The line, or the outline of a filled shape.
        line: Option<Set<String>>,
        /// In points.
        width: Option<Set<f64>>,
        dash: Option<Set<String>>,
        symbol: Option<Set<String>>,
        /// Of the marker, in points.
        size: Option<Set<f64>>,
        points: BTreeMap<usize, SeriesFormat>,
    }
}

settings! {
    GridFormat {
        show: Option<bool>,
        color: Option<Set<String>>,
        /// In points.
        width: Option<Set<f64>>,
        dash: Option<Set<String>>,
    }
}

settings! {
    /// The scale and number format are those of axes with values.
    AxisFormat {
        min: Option<Set<f64>>,
        max: Option<Set<f64>>,
        step: Option<Set<f64>>,
        format: Option<Set<String>>,
        /// The base of a logarithmic scale.
        log: Option<Set<f64>>,
        reversed: Option<bool>,
        hidden: Option<bool>,
        major_grid: GridFormat,
        minor_grid: GridFormat,
    }
}

settings! {
    ChartFormat {
        /// By the number of the series in the chart data.
        series: BTreeMap<usize, SeriesFormat>,
        /// Between the bars of neighboring categories, in % of a bar.
        gap_width: Option<Set<f64>>,
        overlap: Option<Set<f64>>,
        /// The X axis of a scatter or bubble chart.
        category_axis: AxisFormat,
        value_axis: AxisFormat,
        /// `t`, `b`, `l`, `r` or `tr`.
        legend_position: Option<String>,
    }
}

/// Bars standing side by side, as Excel and CellX make them.
const GAP: f64 = 219.0;
const OVERLAP: f64 = -27.0;

const DASHES: [&str; 11] = ["solid", "dot", "dash", "lgDash", "dashDot", "lgDashDot", "lgDashDotDot", "sysDash", "sysDot", "sysDashDot", "sysDashDotDot"];
const SYMBOLS: [&str; 10] = ["none", "circle", "square", "diamond", "triangle", "x", "star", "plus", "dash", "dot"];
const LEGEND_PLACES: [&str; 5] = ["t", "b", "l", "r", "tr"];
/// Theme colors as a chart names them.
const THEME: [&str; 10] = ["bg1", "tx1", "bg2", "tx2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6"];

const SHAPE: &[&str] = &["xfrm", "custGeom", "prstGeom", "noFill", "solidFill", "gradFill", "blipFill", "pattFill", "grpFill", "ln", "effectLst", "effectDag", "scene3d", "sp3d", "extLst"];
const LINE: &[&str] = &["noFill", "solidFill", "gradFill", "pattFill", "prstDash", "custDash", "round", "bevel", "miter", "headEnd", "tailEnd", "extLst"];
const FILLS: [&str; 6] = ["noFill", "solidFill", "gradFill", "blipFill", "pattFill", "grpFill"];
const MARKER: &[&str] = &["symbol", "size", "spPr", "extLst"];
const POINT: &[&str] = &["idx", "invertIfNegative", "marker", "bubble3D", "explosion", "spPr", "pictureOptions", "extLst"];

/// Kinds whose series can be formatted one by one; the others are drawn in
/// colors of their own.
fn series_kind(kind: ChartKind) -> bool {
    !kind.derived() && !kind.stock()
}

/// Kinds with a value axis that can count in powers.
pub(super) fn log_kind(kind: ChartKind) -> bool {
    matches!(kind, ChartKind::Column | ChartKind::Bar | ChartKind::Line | ChartKind::Area | ChartKind::Scatter)
}

/// Kinds with axes that can run backwards.
pub(super) fn reversible(kind: ChartKind) -> bool {
    log_kind(kind) || matches!(kind, ChartKind::Histogram | ChartKind::Waterfall)
}

/// Kinds with a gap between their bars.
pub(super) fn bars(kind: ChartKind) -> bool {
    matches!(kind, ChartKind::Column | ChartKind::Bar)
}

fn value_axis_kind(kind: ChartKind) -> bool {
    !matches!(kind, ChartKind::Pie | ChartKind::Doughnut | ChartKind::Funnel | ChartKind::Treemap)
}

/// The color element of a setting other than `none`.
fn color_xml(text: &str) -> Option<String> {
    if let Some(hex) = text.strip_prefix('#') {
        return (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| format!(r#"<a:srgbClr val="{}"/>"#, hex.to_uppercase()));
    }
    let at = text.find(['+', '-']).unwrap_or(text.len());
    let (name, shade) = text.split_at(at);
    if !THEME.contains(&name) {
        return None;
    }
    let change = if shade.is_empty() {
        String::new()
    } else {
        let n: i32 = shade.parse().ok()?;
        match n {
            1..=99 => format!(r#"<a:lumMod val="{}"/><a:lumOff val="{}"/>"#, (100 - n) * 1000, n * 1000),
            -99..=-1 => format!(r#"<a:lumMod val="{}"/>"#, (100 + n) * 1000),
            _ => return None,
        }
    };
    Some(format!(r#"<a:schemeClr val="{name}">{change}</a:schemeClr>"#))
}

/// `#RRGGBB` of a color setting, or `none`.
fn color_value(text: &str, theme: &Theme) -> Option<String> {
    if text == "none" {
        return Some("none".into());
    }
    color(&parse(&color_xml(text)?)?.1, theme)
}

/// The theme colors in the order of `THEME`, for the palette of the app.
pub(crate) fn theme_palette(theme: &Theme) -> Vec<String> {
    THEME.iter().filter_map(|n| color_value(n, theme)).collect()
}

fn lay<T, U>(set: &Option<Set<T>>, on: &mut Option<U>, f: impl Fn(&T) -> Option<U>) {
    match set {
        None => {}
        Some(Set::Auto) => *on = None,
        Some(Set::To(v)) => *on = f(v),
    }
}

/// Pixels of a line width in points.
fn px(points: &f64) -> Option<f64> {
    Some(points * 4.0 / 3.0)
}

fn dash_look(dash: &String) -> Option<String> {
    (dash != "solid").then(|| dash.clone())
}

impl SeriesFormat {
    fn over(&self, look: &mut SeriesLook, kind: ChartKind, theme: &Theme) {
        let paint = |c: &String| color_value(c, theme);
        let lines = is_line(kind);
        if kind != ChartKind::Scatter {
            lay(&self.line, &mut look.line, paint);
            lay(&self.width, &mut look.line_width, px);
            lay(&self.dash, &mut look.dash, dash_look);
        }
        if !lines {
            lay(&self.fill, &mut look.fill, paint);
            return;
        }
        match &self.symbol {
            None => {}
            Some(Set::To(s)) if s != "none" => {
                look.symbol = Some(s.clone());
                look.marker = look.marker.take().filter(|m| m != "none");
            }
            // A line has no markers and a scatter chart circles by itself.
            other => {
                look.symbol = None;
                look.marker = matches!(other, Some(Set::To(_))).then(|| "none".into());
            }
        }
        if look.marker.as_deref() != Some("none") {
            // Markers are taken away by their shape, not by an empty fill.
            lay(&self.fill, &mut look.marker, |c| paint(c).filter(|c| c != "none"));
        }
        lay(&self.size, &mut look.size, |s| Some(*s));
    }

    fn check(&self) -> bool {
        let ok = color_ok(&self.fill)
            && color_ok(&self.line)
            && within(&self.width, 0.0, 1584.0)
            && one_of(&self.dash, &DASHES)
            && one_of(&self.symbol, &SYMBOLS)
            && within(&self.size, 2.0, 72.0);
        ok && self.points.values().all(|p| p.points.is_empty() && p.check())
    }
}

fn color_ok(c: &Option<Set<String>>) -> bool {
    !matches!(c, Some(Set::To(c)) if c != "none" && color_xml(c).is_none())
}

fn within(v: &Option<Set<f64>>, lo: f64, hi: f64) -> bool {
    !matches!(v, Some(Set::To(v)) if !(*v >= lo && *v <= hi))
}

fn one_of(v: &Option<Set<String>>, list: &[&str]) -> bool {
    !matches!(v, Some(Set::To(v)) if !list.contains(&v.as_str()))
}

impl GridFormat {
    /// `shown`: whether CellX draws these lines by itself.
    fn over(&self, look: &mut Option<GridLook>, shown: bool, theme: &Theme) {
        if *self == GridFormat::default() {
            return;
        }
        let mut g = look.take().unwrap_or(GridLook { show: shown, ..GridLook::default() });
        g.show = self.show.unwrap_or(g.show);
        if g.show {
            lay(&self.color, &mut g.color, |c| color_value(c, theme));
            lay(&self.width, &mut g.width, px);
            lay(&self.dash, &mut g.dash, dash_look);
        } else {
            g = GridLook::default();
        }
        *look = (g != GridLook { show: shown, ..GridLook::default() }).then_some(g);
    }

    fn check(&self) -> bool {
        color_ok(&self.color) && within(&self.width, 0.0, 1584.0) && one_of(&self.dash, &DASHES)
    }
}

impl AxisFormat {
    /// `values`: the axis counts, `own_grid`: CellX draws its gridlines by itself.
    fn over(&self, look: &mut AxisLook, kind: ChartKind, values: bool, own_grid: bool, theme: &Theme) {
        if values {
            lay(&self.min, &mut look.min, |v| Some(*v));
            lay(&self.max, &mut look.max, |v| Some(*v));
            lay(&self.step, &mut look.step, |v| Some(*v));
            lay(&self.format, &mut look.format, |f| Some(f.clone()).filter(|f| !f.eq_ignore_ascii_case("general")));
            if log_kind(kind) {
                lay(&self.log, &mut look.log, |v| Some(*v));
            }
        }
        if reversible(kind) {
            look.reversed = self.reversed.unwrap_or(look.reversed);
        }
        look.hidden = self.hidden.unwrap_or(look.hidden);
        self.major_grid.over(&mut look.major_grid, own_grid, theme);
        self.minor_grid.over(&mut look.minor_grid, false, theme);
    }

    fn check(&self) -> bool {
        let any = |v: &Option<Set<f64>>| within(v, f64::MIN, f64::MAX);
        let text = !matches!(&self.format, Some(Set::To(f)) if f.is_empty() || f.chars().count() > 255 || f.chars().any(|c| c.is_control()));
        any(&self.min) && any(&self.max) && within(&self.step, f64::MIN_POSITIVE, f64::MAX) && within(&self.log, 2.0, 1000.0) && text && self.major_grid.check() && self.minor_grid.check()
    }
}

impl ChartFormat {
    /// The formatting of the file with these settings on top.
    pub(crate) fn over(&self, look: Option<ChartLook>, c: &Chart, series: usize, theme: &Theme) -> Option<ChartLook> {
        let mut look = look.unwrap_or_default();
        look.series.resize(series, None);
        for (i, f) in self.series.iter().filter(|(i, _)| **i < series) {
            let kind = c.kind_of(*i);
            if !series_kind(kind) && kind != ChartKind::Histogram {
                continue;
            }
            let mut s = look.series[*i].take().unwrap_or_default();
            f.over(&mut s, kind, theme);
            for (p, f) in f.points.iter().filter(|_| kind != ChartKind::Histogram) {
                f.over(s.points.entry(*p).or_default(), kind, theme);
            }
            look.series[*i] = (s != SeriesLook::default()).then_some(s);
        }
        if bars(c.kind) {
            lay(&self.gap_width, &mut look.gap_width, |v| Some(*v));
            // Bars of a 3-D chart stand one by one, though CellX draws them flat.
            if !c.original.as_ref().is_some_and(|o| o.file.xml.contains("bar3DChart")) {
                lay(&self.overlap, &mut look.overlap, |v| Some(*v));
            }
        }
        if c.grouping != ChartGrouping::Clustered && c.kind.stackable() {
            look.overlap = None;
        } else if look.gap_width.is_some() != look.overlap.is_some() {
            // One alone stands next to the default of the other.
            look.gap_width = look.gap_width.or(Some(GAP));
            look.overlap = look.overlap.or(Some(OVERLAP));
        }
        if has_axes(c.kind) && value_axis_kind(c.kind) {
            self.value_axis.over(&mut look.value_axis, c.kind, true, true, theme);
            // The spokes of a radar have no settings.
            if c.kind != ChartKind::Radar {
                self.category_axis.over(&mut look.x_axis, c.kind, xy(c.kind), false, theme);
            }
        }
        if let Some(p) = &self.legend_position {
            look.legend_position = Some(p.clone()).filter(|p| p != "b");
        }
        look.drawn()
    }

    /// Refuses values a chart part cannot hold.
    pub(crate) fn check(&self) -> Result<()> {
        let ok = self.series.values().all(SeriesFormat::check)
            && within(&self.gap_width, 0.0, 500.0)
            && within(&self.overlap, -100.0, 100.0)
            && self.category_axis.check()
            && self.value_axis.check()
            && self.legend_position.as_ref().is_none_or(|p| LEGEND_PLACES.contains(&p.as_str()));
        if ok { Ok(()) } else { Err(CellxError::Calc("차트 서식 값이 올바르지 않습니다".into())) }
    }

    /// The series `i` was deleted.
    pub(crate) fn forget_series(&mut self, i: usize) {
        self.series = std::mem::take(&mut self.series).into_iter().filter(|(s, _)| *s != i).map(|(s, f)| (if s > i { s - 1 } else { s }, f)).collect();
    }
}

/// The bounds an axis ends up with: Excel calls a file with others corrupt.
pub(crate) fn check_scales(look: &ChartLook) -> Result<()> {
    for a in [&look.value_axis, &look.x_axis] {
        if matches!((a.min, a.max), (Some(lo), Some(hi)) if lo >= hi) {
            return Err(CellxError::Calc("축의 최솟값은 최댓값보다 작아야 합니다".into()));
        }
        if a.log.is_some() && [a.min, a.max].iter().flatten().any(|v| *v <= 0.0) {
            return Err(CellxError::Calc("로그 눈금의 최솟값과 최댓값은 0보다 커야 합니다".into()));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- reading

impl ChartLook {
    /// `None` when everything is as CellX draws it by itself.
    pub(super) fn drawn(self) -> Option<ChartLook> {
        let plain = ChartLook { series: Vec::new(), ..self.clone() } == ChartLook::default();
        (!plain || self.series.iter().any(|s| s.is_some())).then_some(self)
    }
}

pub(super) fn dash_of(ln: Option<&El>) -> Option<String> {
    ln?.child_val("prstDash").filter(|d| d != "solid" && DASHES.contains(&d.as_str()))
}

pub(super) fn symbol_of(marker: Option<&El>) -> Option<String> {
    marker?.child_val("symbol").filter(|s| s != "none" && SYMBOLS.contains(&s.as_str()))
}

pub(super) fn grid_look(axis: &El, part: &str, own: bool, theme: &Theme) -> Option<GridLook> {
    let Some(g) = axis.child(part) else { return own.then_some(GridLook::default()) };
    let ln = g.at(&["spPr", "ln"]);
    let color = ln.and_then(|l| paint(l, theme));
    let look = GridLook {
        show: color.as_deref() != Some("none"),
        // The colors CellX writes are those it draws by itself.
        color: color.filter(|c| c != "none" && c != if part == "majorGridlines" { "#D9D9D9" } else { "#F2F2F2" }),
        width: ln.and_then(|l| l.attr("w")).and_then(|w| w.parse::<f64>().ok()).map(|w| (w / 9525.0).clamp(0.0, 40.0)).filter(|w| *w != 1.0),
        dash: dash_of(ln),
    };
    (look != GridLook { show: own, ..GridLook::default() }).then_some(look)
}

/// Gap and overlap of the bars. `None` stands for CellX's own bars, which it
/// writes as Excel's defaults.
pub(super) fn gaps(plot: &El) -> (Option<f64>, Option<f64>) {
    let Some(g) = plot.els().find(|g| matches!(g.local(), "barChart" | "bar3DChart")) else { return (None, None) };
    let number = |part: &str| g.child_val(part).and_then(|v| v.trim_end_matches('%').parse::<f64>().ok());
    // What the schema has for those a file leaves out.
    let (gap, overlap) = (number("gapWidth").unwrap_or(150.0), number("overlap").unwrap_or(0.0));
    if group_stacked(g) {
        (Some(gap).filter(|g| *g != 150.0), None)
    } else if (gap, overlap) == (GAP, OVERLAP) {
        (None, None)
    } else {
        (Some(gap), Some(overlap))
    }
}

pub(super) fn legend_place(root: &El) -> Option<String> {
    let l = root.at(&["chart", "legend"])?;
    Some(l.child_val("legendPos").unwrap_or_else(|| "r".into())).filter(|p| p != "b" && LEGEND_PLACES.contains(&p.as_str()))
}

// ---------------------------------------------------------------- writing

/// A series of the chart part that `ChartFormat::series` numbers.
pub(super) struct Numbered {
    pub idx: String,
    pub now: usize,
    pub points: usize,
}

struct Writer<'a> {
    names: &'a Names,
    /// The chart as CellX writes it without settings: what is automatic.
    own: &'a El,
}

/// Writes the settings into a chart part, the file's or CellX's own: only the
/// elements they name are changed.
pub(super) fn apply(names: &Names, root: &mut El, own: &El, c: &ChartXml, series: &[Numbered]) {
    let Some(f) = &c.format else { return };
    let kind_of = |i: usize| c.series_kinds.get(i).and_then(|k| *k).unwrap_or(c.kind);
    let w = Writer { names, own };
    let Some(plot) = plot_mut(root) else { return };
    for s in series {
        let Some(sf) = f.series.get(&s.now) else { continue };
        if !series_kind(kind_of(s.now)) && c.kind != ChartKind::Histogram {
            continue;
        }
        w.series(plot, s, sf, c.kind != ChartKind::Histogram);
    }
    if bars(c.kind) {
        w.gaps(plot, f);
    }
    if has_axes(c.kind) && value_axis_kind(c.kind) {
        let all = places(plot);
        let first = all.iter().find(|p| !p.secondary).or(all.first()).and_then(|p| plot.els().nth(p.group)).or_else(|| plot.els().find(|g| g.local().ends_with("Chart")));
        let ids = first.map(ax_ids).unwrap_or_default();
        for (k, (af, values)) in [(&f.category_axis, xy(c.kind)), (&f.value_axis, true)].into_iter().enumerate() {
            let Some(id) = ids.get(k).filter(|_| k == 1 || c.kind != ChartKind::Radar) else { continue };
            let own_axis = plot_axis_at(own, k);
            if let Some(a) = plot.els_mut().find(|a| is_axis(a) && a.child_val("axId").as_ref() == Some(id)) {
                w.axis(a, af, own_axis, c.kind, values);
            }
        }
    }
    if let (Some(p), Some(l)) = (&f.legend_position, root.child_mut("chart").and_then(|c| c.child_mut("legend"))) {
        if l.child_val("legendPos").unwrap_or_else(|| "r".into()) != *p {
            // A place set by hand would keep the legend where it was.
            l.remove("layout");
        }
        names.set(l, "legendPos", p, super::LEGEND);
    }
}

/// CellX's own category (0) or value axis (1) of the first group.
fn plot_axis_at(own: &El, k: usize) -> Option<&El> {
    let ids = ax_ids(plot(own)?.els().find(|g| g.local().ends_with("Chart"))?);
    plot_axis(own, ids.get(k).cloned())
}

impl Writer<'_> {
    fn el(&self, xml: &str) -> Option<El> {
        self.names.new(xml).pop()
    }

    /// A child, made if it is not there.
    fn ensure<'e>(&self, parent: &'e mut El, name: &str, order: &[&str]) -> Option<&'e mut El> {
        let local = name.rsplit(':').next().unwrap_or(name);
        if parent.child(local).is_none() {
            parent.insert(self.el(&format!("<{name}/>"))?, order);
        }
        parent.child_mut(local)
    }

    /// Fills a shape or draws a line; automatic: as `own` has it.
    fn paint(&self, holder: &mut El, set: &Option<Set<String>>, own: Option<&El>, order: &[&str], alpha: bool) {
        let Some(set) = set else { return };
        let new = match set {
            Set::Auto => own.and_then(|o| o.els().find(|e| FILLS.contains(&e.local()))).cloned(),
            Set::To(c) if c == "none" => self.el("<a:noFill/>"),
            Set::To(c) => {
                let Some(color) = color_xml(c) else { return };
                let mut fill = self.el(&format!("<a:solidFill>{color}</a:solidFill>"));
                if let (true, Some(c), Some(a)) = (alpha, fill.as_mut().and_then(|f| f.els_mut().next()), self.el(r#"<a:alpha val="75000"/>"#)) {
                    c.kids.push(Node::El(a));
                }
                fill
            }
        };
        holder.retain_els(|e| !FILLS.contains(&e.local()));
        if let Some(n) = new {
            holder.insert(n, order);
        }
    }

    /// The line of a shape. `own`: the line CellX would draw.
    fn line(&self, sp: &mut El, color: &Option<Set<String>>, width: &Option<Set<f64>>, dash: &Option<Set<String>>, own: Option<&El>) {
        if color.is_none() && width.is_none() && dash.is_none() {
            return;
        }
        let Some(ln) = self.ensure(sp, "a:ln", SHAPE) else { return };
        self.paint(ln, color, own, LINE, false);
        match width {
            None => {}
            Some(Set::To(w)) => ln.set_attr("w", &((w * 12_700.0).round() as i64).to_string()),
            Some(Set::Auto) => match own.and_then(|o| o.attr("w")) {
                Some(w) => ln.set_attr("w", &w),
                None => ln.attrs.retain(|(n, _)| n != "w"),
            },
        }
        if let Some(d) = dash {
            ln.remove("custDash");
            ln.remove("prstDash");
            if let Set::To(d) = d {
                if let Some(e) = self.el(&format!(r#"<a:prstDash val="{d}"/>"#)) {
                    ln.insert(e, LINE);
                }
            }
        }
    }

    fn series(&self, plot: &mut El, s: &Numbered, f: &SeriesFormat, with_points: bool) {
        let own = self::plot(self.own).and_then(|p| super::series(p, &s.now.to_string()).or_else(|| super::series(p, &s.idx)));
        let Some(g) = plot.els_mut().find(|g| g.els().any(|e| is_series(e, &s.idx))) else { return };
        let Some((kind, three_d)) = group_kind(g) else { return };
        let order = series_order(kind);
        let symbols = |f: &SeriesFormat| matches!(&f.symbol, Some(Set::To(s)) if s != "none");
        if kind == ChartKind::Line && !three_d && (symbols(f) || f.points.values().any(symbols)) {
            self.names.set(g, "marker", "1", GROUP);
        }
        if let (ChartKind::Pie | ChartKind::Doughnut, Some(fill)) = (kind, &f.fill) {
            // Slices of one color, or of a color each: some programs look here first.
            self.names.set(g, "varyColors", if *fill == Set::Auto { "1" } else { "0" }, GROUP);
        }
        let Some(ser) = g.els_mut().find(|e| is_series(e, &s.idx)) else { return };
        self.shape(ser, f, kind, order, own);
        for (i, pf) in f.points.iter().filter(|(i, _)| with_points && **i < s.points) {
            let (sp, marker) = (ser.child("spPr").cloned(), ser.child("marker").cloned());
            let idx = i.to_string();
            let at = |e: &El| e.is("dPt") && e.child_val("idx").as_deref() == Some(&idx);
            if !ser.els().any(at) {
                // A point has the whole formatting, so it starts from the series'.
                let Some(mut p) = self.el(&format!(r#"<c:dPt><c:idx val="{i}"/></c:dPt>"#)) else { return };
                match kind {
                    ChartKind::Column | ChartKind::Bar | ChartKind::Bubble => p.insert(self.names.val("invertIfNegative", "0"), POINT),
                    _ => {}
                }
                p.insert(self.names.val("bubble3D", "0"), POINT);
                if let Some(m) = marker.filter(|_| is_line(kind)) {
                    p.insert(m, POINT);
                }
                if let Some(sp) = sp {
                    p.insert(sp, POINT);
                }
                // In the order of the points.
                let n = |e: &El| e.child_val("idx").and_then(|v| v.parse::<usize>().ok());
                let before = ser.kids.iter().position(|k| matches!(k, Node::El(e) if e.is("dPt") && n(e) > Some(*i)));
                match before {
                    Some(b) => ser.kids.insert(b, Node::El(p)),
                    None => ser.insert(p, order),
                }
            }
            if let Some(p) = ser.els_mut().find(|e| at(e)) {
                self.shape(p, pf, kind, POINT, own);
            }
        }
    }

    /// The formatting of a series or a point (`holder`).
    fn shape(&self, holder: &mut El, f: &SeriesFormat, kind: ChartKind, order: &[&str], own: Option<&El>) {
        let own_sp = own.and_then(|o| o.child("spPr"));
        let own_ln = own_sp.and_then(|s| s.child("ln"));
        if !is_line(kind) {
            if f.fill.is_none() && f.line.is_none() && f.width.is_none() && f.dash.is_none() {
                return;
            }
            let Some(sp) = self.ensure(holder, "c:spPr", order) else { return };
            self.paint(sp, &f.fill, own_sp, SHAPE, kind == ChartKind::Bubble);
            self.line(sp, &f.line, &f.width, &f.dash, own_ln);
            return;
        }
        let of_line = f.line.is_some() || f.width.is_some() || f.dash.is_some();
        if of_line && kind != ChartKind::Scatter {
            if let Some(sp) = self.ensure(holder, "c:spPr", order) {
                self.line(sp, &f.line, &f.width, &f.dash, own_ln);
            }
        }
        let line_color = holder.at(&["spPr", "ln"]).and_then(fill_color).cloned();
        if f.fill.is_some() || f.symbol.is_some() || f.size.is_some() {
            let own_marker = own.and_then(|o| o.child("marker"));
            let Some(m) = self.ensure(holder, "c:marker", order) else { return };
            match &f.symbol {
                None => {}
                Some(Set::To(s)) => self.names.set(m, "symbol", s, MARKER),
                Some(Set::Auto) => match own_marker.and_then(|o| o.child_val("symbol")) {
                    Some(s) => self.names.set(m, "symbol", &s, MARKER),
                    None => m.remove("symbol"),
                },
            }
            match &f.size {
                None => {}
                Some(Set::To(v)) => self.names.set(m, "size", &format!("{}", v.round()), MARKER),
                Some(Set::Auto) => m.remove("size"),
            }
            if f.fill.is_some() {
                if let Some(sp) = self.ensure(m, "c:spPr", MARKER) {
                    self.paint(sp, &f.fill, None, SHAPE, false);
                    self.line(sp, &f.fill, &None, &None, None);
                }
            }
        }
        // CellX draws only the points of a scatter chart; lines a file has go with them.
        if let (ChartKind::Scatter, Some(fill)) = (kind, &f.fill) {
            if let Some(ln) = holder.child_mut("spPr").and_then(|s| s.child_mut("ln")).filter(|l| l.child("solidFill").is_some()) {
                if !matches!(fill, Set::To(c) if c == "none") {
                    self.paint(ln, &f.fill, own_ln, LINE, false);
                }
            }
        }
        // Markers without a color of their own are drawn in the color of the line.
        if let (Some(color), Some(m)) = (line_color, holder.child_mut("marker")) {
            let shown = m.child_val("symbol").is_some_and(|s| s != "none");
            if shown && m.child("spPr").is_none() {
                if let Some(mut sp) = self.el("<c:spPr><a:solidFill/><a:ln><a:solidFill/></a:ln></c:spPr>") {
                    sp.walk_mut(&mut |e| if e.is("solidFill") { e.kids = vec![Node::El(color.clone())] });
                    m.insert(sp, MARKER);
                }
            }
        }
    }

    fn gaps(&self, plot: &mut El, f: &ChartFormat) {
        let of = |g: &El, part: &str| -> Option<String> {
            let (kind, _) = group_kind(g)?;
            self::plot(self.own)?.els().find(|o| group_kind(o).is_some_and(|(k, _)| k == kind))?.child_val(part)
        };
        for g in plot.els_mut().filter(|g| matches!(g.local(), "barChart" | "bar3DChart")) {
            let flat = g.is("barChart") && !group_stacked(g);
            for (part, set, ok) in [("gapWidth", &f.gap_width, true), ("overlap", &f.overlap, flat)] {
                let Some(set) = set.as_ref().filter(|_| ok) else { continue };
                let new = match set {
                    Set::To(v) => Some(v.round().to_string()),
                    Set::Auto => of(g, part),
                };
                match new {
                    Some(v) => self.names.set(g, part, &v, GROUP),
                    None => g.remove(part),
                }
            }
        }
    }

    fn axis(&self, a: &mut El, f: &AxisFormat, own: Option<&El>, kind: ChartKind, values: bool) {
        let names = self.names;
        if let Some(scale) = a.child_mut("scaling") {
            let log = values && log_kind(kind);
            for (part, set, ok) in [("logBase", &f.log, log), ("max", &f.max, values), ("min", &f.min, values)] {
                match set.as_ref().filter(|_| ok) {
                    None => {}
                    Some(Set::To(v)) => names.set(scale, part, &v.to_string(), SCALING),
                    Some(Set::Auto) => scale.remove(part),
                }
            }
            if let Some(r) = f.reversed.filter(|_| reversible(kind)) {
                names.set(scale, "orientation", if r { "maxMin" } else { "minMax" }, SCALING);
            }
        }
        if let Some(h) = f.hidden {
            names.set(a, "delete", if h { "1" } else { "0" }, AXIS);
            if !h && a.child_val("tickLblPos").as_deref() == Some("none") {
                names.set(a, "tickLblPos", "nextTo", AXIS);
            }
        }
        for (part, g, color) in [("majorGridlines", &f.major_grid, "D9D9D9"), ("minorGridlines", &f.minor_grid, "F2F2F2")] {
            let own_line = self.el(&format!(r#"<c:{part}><c:spPr><a:ln w="9525"><a:solidFill><a:srgbClr val="{color}"/></a:solidFill></a:ln></c:spPr></c:{part}>"#));
            let Some(own_line) = own_line else { continue };
            // Lines may be there and not drawn.
            let unseen = a.at(&[part, "spPr", "ln", "noFill"]).is_some();
            match g.show {
                Some(false) => a.remove(part),
                Some(true) if unseen => a.put(own_line.clone(), AXIS),
                Some(true) if a.child(part).is_none() => a.insert(own_line.clone(), AXIS),
                _ => {}
            }
            let Some(line) = a.child_mut(part) else { continue };
            if g.color.is_some() || g.width.is_some() || g.dash.is_some() {
                let own_ln = own_line.at(&["spPr", "ln"]);
                if let Some(sp) = self.ensure(line, "c:spPr", &["spPr"]) {
                    self.line(sp, &g.color, &g.width, &g.dash, own_ln);
                }
            }
        }
        if !values {
            return;
        }
        match &f.format {
            None => {}
            Some(Set::To(code)) => {
                if a.child("numFmt").is_none() {
                    a.insert(El { name: format!("{}numFmt", names.c), attrs: Vec::new(), kids: Vec::new() }, AXIS);
                }
                if let Some(n) = a.child_mut("numFmt") {
                    n.set_attr("formatCode", code);
                    n.set_attr("sourceLinked", "0");
                }
            }
            Some(Set::Auto) => match own.and_then(|o| o.child("numFmt")) {
                Some(n) => a.put(n.clone(), AXIS),
                None => a.remove("numFmt"),
            },
        }
        // Dates and categories count another way.
        if a.is("valAx") {
            match &f.step {
                None => {}
                Some(Set::To(v)) => names.set(a, "majorUnit", &v.to_string(), AXIS),
                Some(Set::Auto) => a.remove("majorUnit"),
            }
        }
    }
}

/// A chart part CellX wrote itself, with the settings of the chart.
pub(crate) fn formatted(xml: String, ch: &ChartXml) -> String {
    if ch.format.is_none() {
        return xml;
    }
    let written = || {
        let (prolog, mut root) = parse(&xml)?;
        let names = Names::of(&mut root)?;
        let own = root.clone();
        apply(&names, &mut root, &own, ch, &numbered_own(ch));
        let mut out = prolog;
        root.write(&mut out);
        roxmltree::Document::parse(&out).ok()?;
        Some(out)
    };
    written().unwrap_or(xml)
}

/// The series of CellX's own chart, which numbers them as the data does.
pub(super) fn numbered_own(ch: &ChartXml) -> Vec<Numbered> {
    ch.data.series.iter().enumerate().map(|(now, s)| Numbered { idx: now.to_string(), now, points: s.values.len() }).collect()
}

#[cfg(test)]
#[path = "chartformat_tests.rs"]
mod tests;
