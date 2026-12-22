//! 오차 막대 of column, bar, line, area, scatter and bubble charts, per series.
//!
//! The settings follow `c:errBars`. The lengths are worked out here, so the
//! screen, printing and dashboards only draw them.

use serde::{Deserialize, Serialize};

use crate::error::{CellxError, Result};
use crate::extras::{parse_range, Chart, ChartData, ChartGrouping, ChartKind};
use crate::ooxml::{abs_range, esc};
use crate::refs;
use crate::value::Scalar;
use crate::workbook::{quote_sheet, CellRange, Workbook};

/// Points a list of typed constants may hold.
const MAX_CONSTANTS: usize = 10_000;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ErrorDirection {
    /// 양쪽
    #[default]
    Both,
    /// 양의 값
    Plus,
    /// 음의 값
    Minus,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ErrorAmount {
    /// 고정 값
    #[default]
    Fixed,
    /// 백분율 of each point's own value.
    Percent,
    /// 표준 편차 times `value`, around the mean of the series.
    StdDev,
    /// 표준 오차, around each point.
    StdError,
    /// 사용자 지정: `plus` and `minus`.
    Custom,
}

/// The error bars of one series in one direction of the plot.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ErrorBars {
    /// Zero-based series index.
    pub series: usize,
    /// Along the X axis (scatter and bubble charts only).
    #[serde(default)]
    pub x: bool,
    #[serde(default)]
    pub direction: ErrorDirection,
    /// 끝 스타일: no cap.
    #[serde(default)]
    pub no_cap: bool,
    #[serde(default)]
    pub amount: ErrorAmount,
    /// The fixed value, percentage or multiplier of the standard deviation.
    #[serde(default)]
    pub value: f64,
    /// Custom amounts: a range such as `D2:D9` or constants such as `{1,2}`.
    #[serde(default)]
    pub plus: String,
    #[serde(default)]
    pub minus: String,
}

/// What the bars of a series look like.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DrawnErrorBars {
    pub series: usize,
    pub x: bool,
    pub cap: bool,
    /// Where every bar is centred; `None`: at its own point.
    pub center: Option<f64>,
    /// Length of each point's bar towards larger and smaller values.
    pub plus: Vec<Option<f64>>,
    pub minus: Vec<Option<f64>>,
}

fn supported(kind: ChartKind) -> bool {
    matches!(kind, ChartKind::Column | ChartKind::Bar | ChartKind::Line | ChartKind::Area | ChartKind::Scatter | ChartKind::Bubble)
}

/// Whether series `series` of a chart can have these bars. A 100% stack has
/// none: its axis counts shares, not the values the amounts are in.
fn applies(c: &Chart, series: usize, x: bool) -> bool {
    let kind = c.series_kinds.get(series).and_then(|k| *k).unwrap_or(c.kind);
    let percent = c.grouping == ChartGrouping::Percent && kind == c.kind && kind.stackable();
    supported(kind) && !percent && (!x || matches!(kind, ChartKind::Scatter | ChartKind::Bubble))
}

fn constants(text: &str) -> Option<Vec<Option<f64>>> {
    let list = text.trim().strip_prefix('{')?.strip_suffix('}')?;
    let values: Vec<Option<f64>> = list
        .split([',', ';'])
        .take(MAX_CONSTANTS)
        .map(|v| v.trim().parse::<f64>().ok().filter(|v| v.is_finite()))
        .collect();
    Some(values)
}

/// Mean and sample standard deviation (STDEV.S) of at least two values.
fn mean_and_deviation(values: &[f64]) -> Option<(f64, f64)> {
    if values.len() < 2 {
        return None;
    }
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let squares: f64 = values.iter().map(|v| (v - mean) * (v - mean)).sum();
    Some((mean, (squares / (n - 1.0)).sqrt()))
}

/// Lengths of the bars of points `values`; `custom` holds the typed amounts.
fn measure(bar: &ErrorBars, values: &[Option<f64>], skip: &[usize], custom: [Option<Vec<Option<f64>>>; 2]) -> DrawnErrorBars {
    let n = values.len();
    let mut center = None;
    let same = |length: Option<f64>| -> [Vec<Option<f64>>; 2] {
        let each: Vec<Option<f64>> = values.iter().map(|v| v.and(length)).collect();
        [each.clone(), each]
    };
    let [plus, minus] = match bar.amount {
        ErrorAmount::Fixed => same(Some(bar.value)),
        ErrorAmount::Percent => {
            let each: Vec<Option<f64>> = values.iter().map(|v| v.map(|v| v.abs() * bar.value / 100.0)).collect();
            [each.clone(), each]
        }
        ErrorAmount::StdDev | ErrorAmount::StdError => {
            let skip: std::collections::HashSet<usize> = skip.iter().copied().collect();
            let shown: Vec<f64> = values.iter().enumerate().filter(|(i, _)| !skip.contains(i)).filter_map(|(_, v)| *v).collect();
            let stats = mean_and_deviation(&shown);
            if bar.amount == ErrorAmount::StdDev {
                center = stats.map(|(mean, _)| mean);
                same(stats.map(|(_, sd)| sd * bar.value))
            } else {
                same(stats.map(|(_, sd)| sd / (shown.len() as f64).sqrt()))
            }
        }
        // One amount goes to every point; blanks and text give no bar.
        ErrorAmount::Custom => custom.map(|amounts| {
            let amounts = amounts.unwrap_or_default();
            (0..n)
                .map(|i| values[i].and(amounts.get(if amounts.len() == 1 { 0 } else { i }).copied().flatten()))
                .collect()
        }),
    };
    let none = || vec![None; n];
    DrawnErrorBars {
        series: bar.series,
        x: bar.x,
        cap: !bar.no_cap,
        center,
        plus: if bar.direction == ErrorDirection::Minus { none() } else { plus },
        minus: if bar.direction == ErrorDirection::Plus { none() } else { minus },
    }
}

impl Chart {
    /// Custom ranges follow a renamed sheet.
    pub(crate) fn rename_error_ranges(&mut self, old_prefix: &str, new_prefix: &str) {
        for bar in &mut self.error_bars {
            for range in [&mut bar.plus, &mut bar.minus] {
                if range.starts_with(old_prefix) {
                    *range = range.replacen(old_prefix, new_prefix, 1);
                }
            }
        }
    }

    /// Custom ranges follow inserted and deleted rows and columns.
    pub(crate) fn shift_error_ranges(&mut self, shift: impl Fn(&str) -> String) {
        for bar in &mut self.error_bars {
            for range in [&mut bar.plus, &mut bar.minus] {
                if !range.is_empty() && !range.starts_with('{') {
                    *range = shift(range);
                }
            }
        }
    }
}

impl Workbook {
    /// The sheet and cells of a custom range of chart `c`.
    fn error_range(&self, c: &Chart, text: &str) -> Option<(u32, CellRange)> {
        let (name, r0, c0, r1, c1) = parse_range(text)?;
        let sheet = match name {
            None => c.sheet,
            Some(n) => self.sheet_names().iter().position(|s| s.eq_ignore_ascii_case(&n))? as u32,
        };
        Some((sheet, CellRange { r0, c0, r1, c1 }))
    }

    /// Up to `n` amounts of a custom range (row by row) or constant list.
    fn error_amounts(&self, c: &Chart, text: &str, n: usize) -> Option<Vec<Option<f64>>> {
        if let Some(values) = constants(text) {
            return Some(values);
        }
        let (sheet, r) = self.error_range(c, text)?;
        let width = (r.c1 - r.c0 + 1).max(1) as usize;
        let cells = width.saturating_mul((r.r1 - r.r0 + 1).max(1) as usize);
        Some(
            (0..cells.min(n))
                .map(|k| match self.value(sheet, r.r0 + (k / width) as i32, r.c0 + (k % width) as i32) {
                    Ok(Scalar::Number(v)) => Some(v),
                    _ => None,
                })
                .collect(),
        )
    }

    /// The bars of a chart whose data is resolved and hidden cells marked.
    pub(crate) fn drawn_error_bars(&self, c: &Chart, data: &ChartData) -> Vec<DrawnErrorBars> {
        c.error_bars
            .iter()
            .filter(|bar| applies(c, bar.series, bar.x))
            .filter_map(|bar| {
                let series = data.series.get(bar.series)?;
                let xs: Vec<Option<f64>>;
                let values = if bar.x {
                    // Text x values count 1, 2, 3…
                    xs = match &data.x_values {
                        Some(x) => x.clone(),
                        None => (1..=series.values.len()).map(|i| Some(i as f64)).collect(),
                    };
                    &xs
                } else {
                    &series.values
                };
                let custom = if bar.amount == ErrorAmount::Custom {
                    [&bar.plus, &bar.minus].map(|t| self.error_amounts(c, t, values.len()))
                } else {
                    [None, None]
                };
                Some(measure(bar, values, &data.hidden_points, custom))
            })
            .collect()
    }

    /// Checks the bars of a chart being changed and writes their ranges with
    /// the sheets' own names, so that renames are followed.
    pub(crate) fn check_error_bars(&self, chart: &mut Chart, series: usize) -> Result<()> {
        chart.error_bars.retain(|b| b.series < series);
        let mut seen = std::collections::HashSet::new();
        chart.error_bars.retain(|b| seen.insert((b.series, b.x)));
        let names = self.sheet_names();
        let stored: Vec<String> = self
            .charts
            .iter()
            .filter(|c| c.id == chart.id)
            .flat_map(|c| c.error_bars.iter().flat_map(|b| [b.plus.clone(), b.minus.clone()]))
            .collect();
        let own = chart.sheet;
        for bar in &mut chart.error_bars {
            if !bar.value.is_finite() || bar.value < 0.0 {
                return Err(CellxError::Calc("오차량은 0 이상의 숫자여야 합니다".into()));
            }
            for text in [&mut bar.plus, &mut bar.minus] {
                *text = text.trim().trim_start_matches('=').to_string();
                // A deleted range stays as it is until the user changes it.
                if text.is_empty() || text.contains("#REF!") || constants(text).is_some() {
                    continue;
                }
                let bad = || CellxError::Calc(format!("오차 범위가 올바르지 않습니다: {text}"));
                let (name, r0, c0, r1, c1) = parse_range(text).ok_or_else(bad)?;
                let sheet = match &name {
                    None => own,
                    Some(n) => match names.iter().position(|s| s.eq_ignore_ascii_case(n)) {
                        Some(i) => i as u32,
                        None if stored.contains(text) => continue,
                        None => return Err(bad()),
                    },
                };
                let a1 = crate::objects::range_a1(CellRange { r0, c0, r1, c1 });
                *text = match names.get(sheet as usize) {
                    Some(n) if sheet != own => format!("{}!{a1}", quote_sheet(n)),
                    _ => a1,
                };
            }
        }
        Ok(())
    }

    /// What `xml` needs of each of the chart's bars.
    pub(crate) fn error_bar_parts(&self, c: &Chart, data: &ChartData) -> Vec<ErrorBarsXml> {
        let names = self.sheet_names();
        c.error_bars
            .iter()
            .filter(|bar| applies(c, bar.series, bar.x) && bar.series < data.series.len())
            .map(|bar| {
                let points = data.series[bar.series].values.len();
                let source = |text: &str| -> Option<String> {
                    let values = self.error_amounts(c, text, points)?;
                    let pts: String = values
                        .iter()
                        .enumerate()
                        .filter_map(|(i, v)| v.map(|v| format!(r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#)))
                        .collect();
                    let cache = format!(r#"<c:formatCode>General</c:formatCode><c:ptCount val="{}"/>{pts}"#, values.len());
                    if constants(text).is_some() {
                        return Some(format!("<c:numLit>{cache}</c:numLit>"));
                    }
                    let (sheet, r) = self.error_range(c, text)?;
                    let f = esc(&abs_range(names.get(sheet as usize)?, ((r.r0, r.c0), (r.r1, r.c1))));
                    Some(format!("<c:numRef><c:f>{f}</c:f><c:numCache>{cache}</c:numCache></c:numRef>"))
                };
                let custom = bar.amount == ErrorAmount::Custom;
                ErrorBarsXml {
                    plus: (custom && bar.direction != ErrorDirection::Minus).then(|| source(&bar.plus)).flatten(),
                    minus: (custom && bar.direction != ErrorDirection::Plus).then(|| source(&bar.minus)).flatten(),
                    bar: bar.clone(),
                }
            })
            .collect()
    }
}

/// One chart's bars with their custom amounts ready for xlsx.
#[derive(Clone, Debug)]
pub(crate) struct ErrorBarsXml {
    pub bar: ErrorBars,
    plus: Option<String>,
    minus: Option<String>,
}

/// `c:errBars` of series `series`, to go after its trendline and before its
/// data. Only scatter, bubble and area series say the direction.
pub(crate) fn xml(bars: &[ErrorBarsXml], series: usize, kind: ChartKind) -> String {
    bars.iter()
        .filter(|b| b.bar.series == series)
        .map(|b| {
            let bar = &b.bar;
            let direction = match kind {
                ChartKind::Scatter | ChartKind::Bubble => {
                    format!(r#"<c:errDir val="{}"/>"#, if bar.x { "x" } else { "y" })
                }
                ChartKind::Area => r#"<c:errDir val="y"/>"#.to_string(),
                _ => String::new(),
            };
            let side = match bar.direction {
                ErrorDirection::Both => "both",
                ErrorDirection::Plus => "plus",
                ErrorDirection::Minus => "minus",
            };
            let (amount, value) = match bar.amount {
                ErrorAmount::Fixed => ("fixedVal", Some(bar.value)),
                ErrorAmount::Percent => ("percentage", Some(bar.value)),
                ErrorAmount::StdDev => ("stdDev", Some(bar.value)),
                ErrorAmount::StdError => ("stdErr", None),
                ErrorAmount::Custom => ("cust", None),
            };
            let value = value.map(|v| format!(r#"<c:val val="{v}"/>"#)).unwrap_or_default();
            let plus = b.plus.as_ref().map(|s| format!("<c:plus>{s}</c:plus>")).unwrap_or_default();
            let minus = b.minus.as_ref().map(|s| format!("<c:minus>{s}</c:minus>")).unwrap_or_default();
            format!(
                r#"<c:errBars>{direction}<c:errBarType val="{side}"/><c:errValType val="{amount}"/><c:noEndCap val="{}"/>{plus}{minus}{value}<c:spPr><a:ln w="9525"><a:solidFill><a:srgbClr val="404040"/></a:solidFill></a:ln></c:spPr></c:errBars>"#,
                u8::from(bar.no_cap)
            )
        })
        .collect()
}

/// The bars of one `c:ser` of a file; `own` is the sheet of the chart.
pub(crate) fn read(ser: roxmltree::Node, kind: ChartKind) -> Vec<ErrorBars> {
    let child = |n: roxmltree::Node, tag: &str| n.children().find(|c| c.has_tag_name(tag)).map(|c| c.attribute("val").map(str::to_string));
    ser.children()
        .filter(|n| n.has_tag_name("errBars"))
        .map(|e| {
            let val = |tag: &str| child(e, tag).flatten();
            let source = |tag: &str| -> String {
                let Some(side) = e.children().find(|c| c.has_tag_name(tag)) else { return String::new() };
                if let Some(f) = side.descendants().find(|c| c.has_tag_name("f")).and_then(|f| f.text()) {
                    return f.trim().to_string();
                }
                let Some(lit) = side.children().find(|c| c.has_tag_name("numLit")) else { return String::new() };
                let count = child(lit, "ptCount").flatten().and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(MAX_CONSTANTS);
                let mut values = vec![String::new(); count];
                for pt in lit.children().filter(|c| c.has_tag_name("pt")) {
                    let at = pt.attribute("idx").and_then(|i| i.parse::<usize>().ok()).and_then(|i| values.get_mut(i));
                    let v = pt.children().find(|c| c.has_tag_name("v")).and_then(|v| v.text()).and_then(|v| v.trim().parse::<f64>().ok());
                    if let (Some(slot), Some(v)) = (at, v) {
                        *slot = v.to_string();
                    }
                }
                if values.is_empty() { String::new() } else { format!("{{{}}}", values.join(",")) }
            };
            ErrorBars {
                series: 0,
                x: matches!(kind, ChartKind::Scatter | ChartKind::Bubble) && val("errDir").as_deref() == Some("x"),
                direction: match val("errBarType").as_deref() {
                    Some("plus") => ErrorDirection::Plus,
                    Some("minus") => ErrorDirection::Minus,
                    _ => ErrorDirection::Both,
                },
                // A boolean element without a value is true.
                no_cap: child(e, "noEndCap").is_some_and(|v| !matches!(v.as_deref(), Some("0" | "false"))),
                amount: match val("errValType").as_deref() {
                    Some("percentage") => ErrorAmount::Percent,
                    Some("stdDev") => ErrorAmount::StdDev,
                    Some("stdErr") => ErrorAmount::StdError,
                    Some("cust") => ErrorAmount::Custom,
                    _ => ErrorAmount::Fixed,
                },
                value: val("val").and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(1.0),
                plus: source("plus"),
                minus: source("minus"),
            }
        })
        .collect()
}

/// A range a file names, written as a chart of sheet `own` keeps it.
pub(crate) fn local_range(text: &str, own: &str) -> String {
    if text.is_empty() || text.starts_with('{') {
        return text.to_string();
    }
    // A name or a list of areas cannot be followed.
    if refs::ref_spans(&format!("={text}")).len() != 1 {
        return String::new();
    }
    let Some((sheet, r0, c0, r1, c1)) = parse_range(text) else { return String::new() };
    let a1 = crate::objects::range_a1(CellRange { r0, c0, r1, c1 });
    match sheet {
        Some(n) if !n.eq_ignore_ascii_case(own) => format!("{}!{a1}", quote_sheet(&n)),
        _ => a1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        let rows = [["", "매출", "비용", "위", "아래"], ["1", "2", "-4", "1", "3"], ["2", "4", "-6", "2", "4"], ["3", "9", "-8", "x", "5"]];
        let cells: Vec<_> = rows
            .iter()
            .enumerate()
            .flat_map(|(r, row)| row.iter().enumerate().map(move |(c, v)| (r as i32 + 1, c as i32 + 1, v.to_string())))
            .collect();
        wb.set_inputs(0, &cells).unwrap();
        wb
    }

    fn chart(wb: &mut Workbook, kind: ChartKind, bars: Vec<ErrorBars>) -> Chart {
        let mut c = wb.add_chart(0, kind, CellRange { r0: 1, c0: 1, r1: 4, c1: 3 }).unwrap();
        c.error_bars = bars;
        wb.update_chart(c.clone()).unwrap();
        wb.charts(0).pop().unwrap()
    }

    fn bar(series: usize, amount: ErrorAmount, value: f64) -> ErrorBars {
        ErrorBars { series, amount, value, ..Default::default() }
    }

    #[test]
    fn amounts_follow_excels_definitions() {
        let mut wb = book();
        let c = chart(&mut wb, ChartKind::Column, vec![bar(0, ErrorAmount::Percent, 50.0), bar(1, ErrorAmount::Percent, 50.0)]);
        let drawn = wb.chart_data(c.id).unwrap().error_bars;
        assert_eq!(drawn[0].plus, [Some(1.0), Some(2.0), Some(4.5)]);
        // A percentage of a negative value is a length all the same.
        assert_eq!(drawn[1].minus, [Some(2.0), Some(3.0), Some(4.0)]);

        let c = chart(&mut wb, ChartKind::Line, vec![bar(0, ErrorAmount::StdDev, 2.0), bar(1, ErrorAmount::StdError, 0.0)]);
        let drawn = wb.chart_data(c.id).unwrap().error_bars;
        // 2, 4, 9: mean 5, sample variance 13; centred on the mean.
        assert_eq!(drawn[0].center, Some(5.0));
        assert!((drawn[0].plus[0].unwrap() - 2.0 * 13f64.sqrt()).abs() < 1e-12);
        // -4, -6, -8: s = 2, centred on each point.
        assert_eq!(drawn[1].center, None);
        assert!((drawn[1].plus[2].unwrap() - 2.0 / 3f64.sqrt()).abs() < 1e-12);
    }

    #[test]
    fn custom_ranges_directions_and_unsupported_series() {
        let mut wb = book();
        let custom = ErrorBars { plus: "=$D$2:$D$4".into(), minus: "{2}".into(), no_cap: true, ..bar(0, ErrorAmount::Custom, 0.0) };
        let minus = ErrorBars { direction: ErrorDirection::Minus, ..bar(1, ErrorAmount::Fixed, 1.0) };
        let x = ErrorBars { x: true, ..bar(0, ErrorAmount::Fixed, 1.0) };
        let c = chart(&mut wb, ChartKind::Column, vec![custom, minus, x, bar(7, ErrorAmount::Fixed, 1.0)]);
        // The series that is not there is dropped; X bars are kept but not drawn.
        assert_eq!(c.error_bars.len(), 3);
        let drawn = wb.chart_data(c.id).unwrap().error_bars;
        assert_eq!(drawn.len(), 2);
        assert_eq!((drawn[0].cap, &drawn[0].plus[..]), (false, &[Some(1.0), Some(2.0), None][..]));
        assert_eq!(drawn[0].minus, [Some(2.0); 3]);
        assert_eq!(drawn[1].plus, [None; 3]);

        let mut percent = c.clone();
        percent.grouping = ChartGrouping::Percent;
        wb.update_chart(percent).unwrap();
        assert!(wb.chart_data(c.id).unwrap().error_bars.is_empty());

        for bad in [ErrorBars { plus: "없음".into(), ..bar(0, ErrorAmount::Custom, 0.0) }, bar(0, ErrorAmount::Fixed, -1.0)] {
            let mut wrong = c.clone();
            wrong.error_bars = vec![bad];
            assert!(wb.update_chart(wrong).is_err());
        }
    }

    #[test]
    fn custom_ranges_follow_rows_columns_and_sheet_names() {
        let mut wb = book();
        wb.add_sheet().unwrap();
        let other = wb.sheet_names()[1].clone();
        let custom = ErrorBars { plus: "D2:D4".into(), minus: format!("{}!E2:E4", other.to_lowercase()), ..bar(0, ErrorAmount::Custom, 0.0) };
        let c = chart(&mut wb, ChartKind::Column, vec![custom]);
        assert_eq!(c.error_bars[0].minus, format!("{other}!E2:E4"));
        wb.insert_rows(0, 2, 1).unwrap();
        wb.insert_columns(0, 1, 1).unwrap();
        wb.rename_sheet(1, "오차 값").unwrap();
        let bars = &wb.charts(0)[0].error_bars[0];
        assert_eq!((bars.plus.as_str(), bars.minus.as_str()), ("E3:E5", "'오차 값'!E2:E4"));
        wb.undo().unwrap();
        assert_eq!(wb.charts(0)[0].error_bars[0].minus, format!("{other}!E2:E4"));
    }

    /// Names of the children of every `c:ser`, in order.
    fn series_children(xml: &str) -> Vec<Vec<String>> {
        let doc = roxmltree::Document::parse(xml).unwrap();
        doc.descendants()
            .filter(|n| n.has_tag_name("ser"))
            .map(|s| s.children().map(|c| c.tag_name().name().to_string()).collect())
            .collect()
    }

    #[test]
    fn xlsx_keeps_the_bars_in_schema_order() {
        let dir = crate::project::new_work_dir().unwrap();
        for kind in [ChartKind::Column, ChartKind::Bar, ChartKind::Line, ChartKind::Area, ChartKind::Scatter, ChartKind::Bubble] {
            let mut wb = book();
            let custom = ErrorBars { plus: "D2:D4".into(), minus: "{1,,2}".into(), no_cap: true, ..bar(0, ErrorAmount::Custom, 0.0) };
            let mut bars = vec![custom, ErrorBars { direction: ErrorDirection::Plus, ..bar(0, ErrorAmount::StdDev, 1.5) }];
            let xy = matches!(kind, ChartKind::Scatter | ChartKind::Bubble);
            // A second series has bars of its own, or X bars where there are any.
            bars[1].series = usize::from(!xy && kind != ChartKind::Bubble);
            bars[1].x = xy;
            let mut c = chart(&mut wb, kind, bars.clone());
            c.trendline = true;
            c.data_labels = true;
            wb.update_chart(c.clone()).unwrap();
            let path = dir.join(format!("{kind:?}.xlsx"));
            let bytes = wb.xlsx_bytes().unwrap();
            std::fs::write(&path, &bytes).unwrap();

            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
            let xml = crate::ooxml::read_part(&mut zip, "xl/charts/chart1.xml").unwrap();
            for names in series_children(&xml) {
                let at = |n: &str| names.iter().position(|x| x == n);
                if let Some(e) = at("errBars") {
                    assert!(at("dLbls").is_none_or(|d| d < e) && at("trendline").is_none_or(|t| t < e), "{names:?}");
                    assert!(e < at("cat").or(at("xVal")).or(at("val")).unwrap(), "{names:?}");
                }
            }
            let doc = roxmltree::Document::parse(&xml).unwrap();
            let order = ["errDir", "errBarType", "errValType", "noEndCap", "plus", "minus", "val", "spPr"];
            let mut count = 0;
            for e in doc.descendants().filter(|n| n.has_tag_name("errBars")) {
                count += 1;
                let places: Vec<usize> = e.children().map(|c| order.iter().position(|o| *o == c.tag_name().name()).unwrap()).collect();
                assert!(places.windows(2).all(|w| w[0] < w[1]), "{kind:?} {places:?}");
                assert_eq!(e.children().any(|c| c.has_tag_name("errDir")), xy || kind == ChartKind::Area, "{kind:?}");
            }
            assert_eq!(count, 2, "{kind:?}");
            assert!(xml.contains("$D$2:$D$4</c:f>"), "{kind:?}");

            let back = Workbook::open_xlsx(&path).unwrap().charts(0).remove(0);
            assert_eq!(back.error_bars.len(), 2, "{kind:?}");
            let custom = &back.error_bars[0];
            assert_eq!((custom.plus.as_str(), custom.minus.as_str(), custom.no_cap), ("D2:D4", "{1,,2}", true));
            let other = &back.error_bars[1];
            assert_eq!((other.series, other.x, other.direction, other.amount, other.value), (bars[1].series, xy, ErrorDirection::Plus, ErrorAmount::StdDev, 1.5));
        }
    }
}
