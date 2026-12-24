//! Stock charts (주식형) and funnel charts (깔때기).
//!
//! A stock chart is Excel's `c:stockChart`: line series in the fixed order of
//! its kind, joined by high-low lines and, with open prices, up-down bars; the
//! volumes are columns on an axis of their own. Excel's funnel is a `cx:chart`
//! part, so CellX saves it as stacked bars on an invisible base, as it does a
//! waterfall (`chartkinds`).

use std::collections::HashSet;

use crate::chartkinds::{name_xml, num_lit, str_lit, ChartSource, AXES, SHOW};
use crate::extras::{default_series_in_rows, ChartData, ChartKind, Series};
use crate::ooxml::{abs_range, esc, str_cache, ChartXml};
use crate::workbook::CellRange;
use crate::{CellxError, Result};

pub(crate) fn has_volume(kind: ChartKind) -> bool {
    matches!(kind, ChartKind::StockVhlc | ChartKind::StockVohlc)
}

fn has_open(kind: ChartKind) -> bool {
    matches!(kind, ChartKind::StockOhlc | ChartKind::StockVohlc)
}

/// Excel wants the series of a stock chart in columns; rows are taken only when
/// their number fits and that of the columns does not. `n`: value series.
pub(crate) fn series_in_rows(r: CellRange, n: usize) -> bool {
    let fits = |lines: i32| lines == n as i32 || lines == n as i32 + 1;
    match (fits(r.c1 - r.c0 + 1), fits(r.r1 - r.r0 + 1)) {
        (true, _) => false,
        (false, true) => true,
        _ => default_series_in_rows(r.r0, r.c0, r.r1, r.c1),
    }
}

/// Refuses a stock chart of other than its series, saying which it takes.
pub(crate) fn check_series(kind: ChartKind, data: &ChartData) -> Result<()> {
    let Some(n) = kind.stock_series() else { return Ok(()) };
    if data.series.len() == n {
        return Ok(());
    }
    let order = match kind {
        ChartKind::StockHlc => "고가, 저가, 종가",
        ChartKind::StockOhlc => "시가, 고가, 저가, 종가",
        ChartKind::StockVhlc => "거래량, 고가, 저가, 종가",
        _ => "거래량, 시가, 고가, 저가, 종가",
    };
    Err(CellxError::Calc(format!(
        "이 주식형 차트에는 값 열이 {order} 순서로 {n}개 있어야 합니다(앞에 날짜 열 하나 가능). 선택한 범위의 값 열은 {}개입니다",
        data.series.len()
    )))
}

/// `stock_count`: not the series of the kind. `stock_order`: some high is not
/// the highest, or some low not the lowest, price of its point, so the columns
/// are probably in another order.
pub(crate) fn stock_note(kind: ChartKind, data: &ChartData) -> Option<&'static str> {
    if data.series.len() != kind.stock_series()? {
        return Some("stock_count");
    }
    let prices = &data.series[usize::from(has_volume(kind))..];
    let high = usize::from(has_open(kind));
    let hidden: HashSet<usize> = data.hidden_points.iter().copied().collect();
    let wrong = (0..data.categories.len()).filter(|i| !hidden.contains(i)).any(|i| {
        let at = |s: &Series| s.values.get(i).copied().flatten();
        let (top, bottom) = (at(&prices[high]), at(&prices[high + 1]));
        prices.iter().filter_map(at).any(|v| top.is_some_and(|t| v > t) || bottom.is_some_and(|b| v < b))
    });
    wrong.then_some("stock_order")
}

/// What a stock chart written as a line chart was.
pub(crate) fn source_of(ch: &ChartXml) -> ChartSource {
    let range = ch.data.series.iter().flat_map(|s| [s.values_ref.0, s.values_ref.1])
        .chain(ch.data.series.iter().filter_map(|s| s.name_ref))
        .chain(ch.data.categories_ref.into_iter().flat_map(|r| [r.0, r.1]))
        .fold(None, |a: Option<(i32, i32, i32, i32)>, (r, c)| {
            Some(a.map_or((r, c, r, c), |a| (a.0.min(r), a.1.min(c), a.2.max(r), a.3.max(c))))
        });
    let (r0, c0, r1, c1) = range.unwrap_or((1, 1, 1, 1));
    // In rows when a series runs along one.
    let series_in_rows = ch.data.series.first().is_some_and(|s| s.values_ref.0 .0 == s.values_ref.1 .0 && s.values_ref.0 .1 != s.values_ref.1 .1);
    let a1 = crate::objects::range_a1(CellRange { r0, c0, r1, c1 });
    ChartSource {
        kind: ch.kind,
        range: format!("{}!{a1}", crate::workbook::quote_sheet(&ch.data_sheet)),
        series_in_rows,
        data_labels: ch.data_labels,
        bins: Default::default(),
        totals: Vec::new(),
        waterfall_colors: Default::default(),
        quartile_inclusive: false,
        format: ch.format.clone(),
    }
}

// ---------------------------------------------------------------- xlsx

fn line(color: &str) -> String {
    format!(r#"<c:spPr><a:ln w="9525"><a:solidFill><a:srgbClr val="{color}"/></a:solidFill></a:ln></c:spPr>"#)
}

fn values_xml(sheet: &str, s: &Series) -> String {
    let pts: String = s.values.iter().enumerate()
        .filter_map(|(i, v)| v.map(|v| format!(r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#)))
        .collect();
    format!(
        r#"<c:val><c:numRef><c:f>{}</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="{}"/>{pts}</c:numCache></c:numRef></c:val>"#,
        esc(&abs_range(sheet, s.values_ref)),
        s.values.len()
    )
}

/// The groups of a stock chart: the volume columns, if any, on the first pair
/// of axes, then `c:stockChart` on the second (on the first without volumes).
pub(crate) fn stock_xml(ch: &ChartXml) -> String {
    let d = &ch.data;
    let sheet = &ch.data_sheet;
    let cat = d.categories_ref.map_or_else(String::new, |r| {
        format!(r#"<c:cat><c:strRef><c:f>{}</c:f>{}</c:strRef></c:cat>"#, esc(&abs_range(sheet, r)), str_cache(&d.categories))
    });
    let tx = |s: &Series| match s.name_ref {
        Some(cell) => format!(
            r#"<c:tx><c:strRef><c:f>{}</c:f>{}</c:strRef></c:tx>"#,
            esc(&abs_range(sheet, (cell, cell))),
            str_cache(std::slice::from_ref(&s.name))
        ),
        None => format!("<c:tx><c:v>{}</c:v></c:tx>", esc(&s.name)),
    };
    let labels = |kind| if ch.data_labels { crate::ooxml::data_labels_xml(kind, false) } else { String::new() };
    let volume = usize::from(has_volume(ch.kind));
    let mut out = String::new();
    if let Some(s) = d.series.first().filter(|_| volume == 1) {
        out = format!(
            r#"<c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:varyColors val="0"/><c:ser><c:idx val="0"/><c:order val="0"/>{}<c:spPr><a:solidFill><a:srgbClr val="4472C4"/></a:solidFill></c:spPr><c:invertIfNegative val="0"/>{}{cat}{}</c:ser><c:gapWidth val="150"/>{AXES}</c:barChart>"#,
            tx(s),
            labels(ChartKind::Column),
            values_xml(sheet, s)
        );
    }
    out.push_str("<c:stockChart>");
    let close = d.series.len() - 1;
    for (i, s) in d.series.iter().enumerate().skip(volume) {
        // A chart without open prices marks the close with a dash.
        let marker = if i == close && !has_open(ch.kind) {
            r#"<c:marker><c:symbol val="dot"/><c:size val="6"/><c:spPr><a:solidFill><a:srgbClr val="404040"/></a:solidFill><a:ln><a:solidFill><a:srgbClr val="404040"/></a:solidFill></a:ln></c:spPr></c:marker>"#
        } else {
            r#"<c:marker><c:symbol val="none"/></c:marker>"#
        };
        out.push_str(&format!(
            r#"<c:ser><c:idx val="{i}"/><c:order val="{i}"/>{}<c:spPr><a:ln w="19050"><a:noFill/></a:ln></c:spPr>{marker}{}{cat}{}<c:smooth val="0"/></c:ser>"#,
            tx(s),
            labels(ChartKind::Line),
            values_xml(sheet, s)
        ));
    }
    out.push_str(&format!("<c:hiLowLines>{}</c:hiLowLines>", line("404040")));
    if has_open(ch.kind) {
        let bar = |fill: &str| format!(
            r#"<c:spPr><a:solidFill><a:srgbClr val="{fill}"/></a:solidFill><a:ln w="9525"><a:solidFill><a:srgbClr val="404040"/></a:solidFill></a:ln></c:spPr>"#
        );
        out.push_str(&format!(
            r#"<c:upDownBars><c:gapWidth val="150"/><c:upBars>{}</c:upBars><c:downBars>{}</c:downBars></c:upDownBars>"#,
            bar("FFFFFF"),
            bar("404040")
        ));
    }
    if volume == 1 {
        out.push_str(r#"<c:axId val="444444444"/><c:axId val="333333333"/></c:stockChart>"#);
    } else {
        out.push_str(&format!("{AXES}</c:stockChart>"));
    }
    out
}

/// The kind of a `c:stockChart` as Excel arranges it: three or four series,
/// alone or after a chart of one column series (the volumes).
pub(crate) fn read_kind(groups: &[roxmltree::Node]) -> Option<ChartKind> {
    let series = |g: &roxmltree::Node| g.children().filter(|n| n.has_tag_name("ser")).count();
    let order = |g: &roxmltree::Node| g.children().filter(|n| n.has_tag_name("ser"))
        .filter_map(|s| s.children().find(|n| n.has_tag_name("order"))?.attribute("val")?.parse::<usize>().ok())
        .min();
    let (stock, volume) = match groups {
        [s] => (s, None),
        [v, s] => (s, Some(v)),
        _ => return None,
    };
    if stock.tag_name().name() != "stockChart" {
        return None;
    }
    if let Some(v) = volume {
        let columns = v.tag_name().name() == "barChart"
            && !v.children().any(|n| n.has_tag_name("barDir") && n.attribute("val") == Some("bar"));
        if !columns || series(v) != 1 || order(v) >= order(stock) {
            return None;
        }
    }
    match (volume.is_some(), series(stock)) {
        (false, 3) => Some(ChartKind::StockHlc),
        (false, 4) => Some(ChartKind::StockOhlc),
        (true, 3) => Some(ChartKind::StockVhlc),
        (true, 4) => Some(ChartKind::StockVohlc),
        _ => None,
    }
}

// ---------------------------------------------------------------- funnel

/// A funnel has no bar for a value below zero; says whether there was one.
pub(crate) fn drop_negatives(s: &mut Series, hidden: &HashSet<usize>) -> bool {
    let mut any = false;
    for (i, v) in s.values.iter_mut().enumerate() {
        if v.is_some_and(|v| v < 0.0) {
            *v = None;
            any |= !hidden.contains(&i);
        }
    }
    any
}

/// Stacked bars: an invisible base that centres each value on the widest one.
/// The plot, the legend entry to leave out, and the bounds of the value axis.
pub(crate) fn funnel_xml(ch: &ChartXml, s: Option<&Series>, labels: bool) -> (String, Vec<usize>, Option<(f64, f64)>) {
    let d = &ch.data;
    let hidden: HashSet<usize> = d.hidden_points.iter().copied().collect();
    let points: Vec<(String, Option<f64>)> = s.into_iter().flat_map(|s| s.values.iter().enumerate())
        .filter(|(i, _)| !hidden.contains(i))
        .map(|(i, v)| (d.categories.get(i).cloned().unwrap_or_default(), *v))
        .collect();
    let max = points.iter().filter_map(|p| p.1).fold(0.0, f64::max);
    // A chart without numbers still needs a point to be a valid series.
    let (cats, values): (Vec<String>, Vec<Option<f64>>) =
        if points.is_empty() { (vec![" ".into()], vec![Some(0.0)]) } else { points.into_iter().unzip() };
    let base: Vec<Option<f64>> = values.iter().map(|v| Some((max - v.unwrap_or(0.0)) / 2.0)).collect();
    let cats = str_lit(&cats);
    let labels = if labels { format!(r#"<c:dLbls><c:dLblPos val="ctr"/>{SHOW}</c:dLbls>"#) } else { String::new() };
    let plot = format!(
        r#"<c:barChart><c:barDir val="bar"/><c:grouping val="stacked"/><c:varyColors val="0"/><c:ser><c:idx val="0"/><c:order val="0"/><c:tx><c:v> </c:v></c:tx><c:spPr><a:noFill/><a:ln><a:noFill/></a:ln></c:spPr><c:invertIfNegative val="0"/>{cats}{}</c:ser><c:ser><c:idx val="1"/><c:order val="1"/>{}<c:spPr><a:solidFill><a:srgbClr val="4472C4"/></a:solidFill></c:spPr><c:invertIfNegative val="0"/>{labels}{cats}{}</c:ser><c:gapWidth val="10"/><c:overlap val="100"/>{AXES}</c:barChart>"#,
        num_lit(&base),
        name_xml(ch, s),
        num_lit(&values)
    );
    (plot, vec![0], (max > 0.0).then_some((0.0, max)))
}

#[cfg(test)]
#[path = "stockfunnel_tests.rs"]
mod tests;
