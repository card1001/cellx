//! Objects that live beside the cells: charts and pivot tables.
//! (Memos are stored in IronCalc's worksheet `comments`.)

use crate::bubblebox::BoxStats;
use crate::calcfield::PivotCalcField;
use crate::errorbars::{DrawnErrorBars, ErrorBars};
use serde::{Deserialize, Serialize};

use crate::chartkeep::{format::ChartFormat, ChartLook, ChartOriginal};
use crate::chartkinds::{HistogramBins, WaterfallColors};
use crate::refs;
use crate::value::Scalar;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartKind {
    /// Clustered column (세로 막대형).
    Column,
    /// Clustered bar (가로 막대형).
    Bar,
    Line,
    Pie,
    Doughnut,
    Area,
    Scatter,
    /// 방사형.
    Radar,
    /// 히스토그램: how many values fall in each bin.
    Histogram,
    /// 폭포: rises and falls from the sum so far.
    Waterfall,
    /// 거품형: points of x and y, with an area proportional to a size.
    Bubble,
    /// 상자 수염: quartiles, mean and outliers of each group of values.
    BoxPlot,
    /// 주식형: 고가-저가-종가.
    StockHlc,
    /// 주식형: 시가-고가-저가-종가.
    StockOhlc,
    /// 주식형: 거래량-고가-저가-종가.
    StockVhlc,
    /// 주식형: 거래량-시가-고가-저가-종가.
    StockVohlc,
    /// 깔때기: centred bars, one under the other.
    Funnel,
    /// 트리맵: nested rectangles with areas proportional to the values
    /// (`treemap`); kept in `.cellx` only.
    Treemap,
}

/// How the series of a chart share the value axis (묶은·누적·100% 기준 누적).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChartGrouping {
    #[default]
    Clustered,
    Stacked,
    /// Each category adds up to 100%.
    Percent,
}

impl ChartKind {
    /// Excel stacks bars, lines and areas only.
    pub fn stackable(self) -> bool {
        matches!(self, ChartKind::Column | ChartKind::Bar | ChartKind::Line | ChartKind::Area)
    }

    /// Draws numbers worked out from the cells (`chartkinds`).
    pub fn derived(self) -> bool {
        matches!(self, ChartKind::Histogram | ChartKind::Waterfall | ChartKind::BoxPlot | ChartKind::Funnel | ChartKind::Treemap)
    }

    /// The value series a stock chart takes, in its fixed order.
    pub fn stock_series(self) -> Option<usize> {
        match self {
            ChartKind::StockHlc => Some(3),
            ChartKind::StockOhlc | ChartKind::StockVhlc => Some(4),
            ChartKind::StockVohlc => Some(5),
            _ => None,
        }
    }

    pub fn stock(self) -> bool {
        self.stock_series().is_some()
    }

    /// Kinds Excel has a linear trendline for, when not stacked.
    pub fn trendline(self) -> bool {
        !self.derived() && !self.stock() && !matches!(self, ChartKind::Pie | ChartKind::Doughnut | ChartKind::Radar | ChartKind::Bubble)
    }
}

/// Where a chart sits: its top-left cell (1-based), an offset inside it, and its size, in pixels.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Anchor {
    pub row: i32,
    pub col: i32,
    pub dx: f64,
    pub dy: f64,
    pub width: f64,
    pub height: f64,
    /// 「개체 인쇄」 is off (xlsx `clientData fPrintsWithSheet="0"`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_print: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Chart {
    pub id: u32,
    pub sheet: u32,
    pub kind: ChartKind,
    /// Empty: no title (or the single series name, like Excel).
    pub title: String,
    /// Source range, e.g. `A1:C10` or `Sheet2!A1:C10`.
    pub range: String,
    pub series_in_rows: bool,
    pub legend: bool,
    /// 추세선 (선형) on every series.
    #[serde(default)]
    pub trendline: bool,
    /// Per-series chart kind; absent entries inherit the chart default.
    #[serde(default)]
    pub series_kinds: Vec<Option<ChartKind>>,
    /// Zero-based series indexes drawn on the secondary value axis.
    #[serde(default)]
    pub secondary_axis_series: Vec<usize>,
    #[serde(default)]
    pub secondary_axis_min: Option<f64>,
    #[serde(default)]
    pub secondary_axis_max: Option<f64>,
    /// 숨겨진 셀 데이터 표시: also draw hidden rows and columns (xlsx
    /// `plotVisOnly` 0). Off by default, as in Excel.
    #[serde(default)]
    pub show_hidden: bool,
    /// Applies to the series of the chart's own kind; series with a kind of
    /// their own are not stacked. Ignored by kinds that cannot be stacked.
    #[serde(default)]
    pub grouping: ChartGrouping,
    /// 데이터 레이블: the value next to every point.
    #[serde(default)]
    pub data_labels: bool,
    /// Title of the category axis (the X axis of a scatter chart); empty: none.
    #[serde(default)]
    pub category_axis_title: String,
    /// Title of the primary value axis; empty: none.
    #[serde(default)]
    pub value_axis_title: String,
    /// Bins of a histogram.
    #[serde(default)]
    pub bins: HistogramBins,
    /// Points of a waterfall that are totals, counted from the start of
    /// `range` (a header cell included), so that they stay with their cells.
    #[serde(default)]
    pub totals: Vec<usize>,
    #[serde(default)]
    pub waterfall_colors: WaterfallColors,
    /// Quartiles of a box plot with the median included (QUARTILE.INC);
    /// off: excluded (QUARTILE.EXC), Excel's default.
    #[serde(default)]
    pub quartile_inclusive: bool,
    /// 오차 막대 of the series that have them.
    #[serde(default)]
    pub error_bars: Vec<ErrorBars>,
    /// 피벗 차트: the pivot table it shows; `range` then follows the pivot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<u32>,
    /// 차트 서식: what the user set on top of the formatting of `original`,
    /// which stays the source of truth for the rest (`chartkeep::format`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<ChartFormat>,
    pub anchor: Anchor,
    /// The chart part of the xlsx file it was read from, which saving changes
    /// only where the chart was changed (`chartkeep`).
    #[serde(skip)]
    pub original: Option<ChartOriginal>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Series {
    pub name: String,
    /// Absolute reference of the name cell (for xlsx), if any.
    pub name_ref: Option<(i32, i32)>,
    pub values: Vec<Option<f64>>,
    /// Data cells (first, last).
    pub values_ref: ((i32, i32), (i32, i32)),
    /// Bubble sizes and their cells (a bubble chart only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sizes: Vec<Option<f64>>,
    #[serde(default)]
    pub sizes_ref: Option<((i32, i32), (i32, i32))>,
}

/// A bar of a waterfall on the value axis.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct WaterfallBar {
    pub from: f64,
    pub to: f64,
    pub total: bool,
}

/// What a chart draws, resolved from its range.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ChartData {
    pub title: String,
    pub categories: Vec<String>,
    /// Numeric x values (scatter charts).
    pub x_values: Option<Vec<Option<f64>>>,
    pub categories_ref: Option<((i32, i32), (i32, i32))>,
    pub series: Vec<Series>,
    /// Sheet the data comes from.
    pub sheet: u32,
    /// Series (indexes into `series`) and points (indexes into `categories`
    /// and each series' values) in hidden rows or columns, which the chart
    /// does not draw unless it shows hidden data.
    #[serde(default)]
    pub hidden_series: Vec<usize>,
    #[serde(default)]
    pub hidden_points: Vec<usize>,
    /// Cells of the range before the first point (1 with a header, else 0).
    #[serde(default)]
    pub first_point: usize,
    /// The bars of a waterfall, one for each category.
    #[serde(default)]
    pub waterfall: Option<Vec<WaterfallBar>>,
    /// The boxes of a box plot: for each series, one for each category.
    #[serde(default)]
    pub boxes: Option<Vec<Vec<Option<BoxStats>>>>,
    /// Error bars, lengths worked out (indexes into `series` and `categories`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub error_bars: Vec<DrawnErrorBars>,
    /// The rectangles of a treemap: the top groups, largest first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<Vec<crate::treemap::TreeNode>>,
    /// What the user should know about the data (`stock_count`, `stock_order`,
    /// `negative`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Colors and axis scales of the xlsx file the chart came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<ChartLook>,
    /// The points of a pivot chart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<crate::pivotchart::PivotPoints>,
    /// The theme colors of the workbook, for choosing one by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub theme: Vec<String>,
}

impl ChartData {
    /// Marks the series and points that sit in hidden rows or columns
    /// (`hidden_row`, `hidden_col`), as Excel leaves them out of the chart.
    pub fn mark_hidden(&mut self, series_in_rows: bool, hidden_row: impl Fn(i32) -> bool, hidden_col: impl Fn(i32) -> bool) {
        let (line_hidden, pos_hidden): (&dyn Fn(i32) -> bool, &dyn Fn(i32) -> bool) =
            if series_in_rows { (&hidden_row, &hidden_col) } else { (&hidden_col, &hidden_row) };
        let line_of = |cell: (i32, i32)| if series_in_rows { cell.0 } else { cell.1 };
        let pos_of = |cell: (i32, i32)| if series_in_rows { cell.1 } else { cell.0 };
        self.hidden_series = self.series.iter().enumerate()
            .filter(|(_, s)| line_hidden(line_of(s.values_ref.0)) || s.sizes_ref.is_some_and(|r| line_hidden(line_of(r.0))))
            .map(|(i, _)| i)
            .collect();
        let first = self.series.first().map(|s| s.values_ref.0)
            .or(self.categories_ref.map(|r| r.0));
        self.hidden_points = match first {
            Some(cell) => (0..self.categories.len()).filter(|i| pos_hidden(pos_of(cell) + *i as i32)).collect(),
            None => Vec::new(),
        };
    }
}

/// A range on a sheet: (sheet name if given, r0, c0, r1, c1).
pub fn parse_range(range: &str) -> Option<(Option<String>, i32, i32, i32, i32)> {
    let spans = refs::ref_spans(&format!("={}", range.trim()));
    let s = spans.first()?;
    Some((s.sheet.clone(), s.r0, s.c0, s.r1, s.c1))
}

fn is_label(v: &Scalar) -> bool {
    matches!(v, Scalar::Text(_) | Scalar::Bool(_))
}

fn number(v: &Scalar) -> Option<f64> {
    match v {
        Scalar::Number(n) => Some(*n),
        _ => None,
    }
}

/// Excel's default: one series per column unless the range is wider than it is tall.
pub fn default_series_in_rows(r0: i32, c0: i32, r1: i32, c1: i32) -> bool {
    (c1 - c0) > (r1 - r0)
}

/// Resolves chart data from a range, finding header rows and columns as Excel does:
/// a first row or column holding text is used for names and categories.
/// `given` says that the first line is known to hold the categories, and the
/// first cell of every line its name.
#[allow(clippy::too_many_arguments)]
pub fn chart_data(
    kind: ChartKind,
    title: &str,
    sheet: u32,
    (r0, c0, r1, c1): (i32, i32, i32, i32),
    series_in_rows: bool,
    given: (bool, bool),
    value: impl Fn(i32, i32) -> Scalar,
    text: impl Fn(i32, i32) -> String,
) -> ChartData {
    // Work in a transposed frame when series run along rows: "lines" are series.
    let (lines0, lines1, pos0, pos1) = if series_in_rows { (r0, r1, c0, c1) } else { (c0, c1, r0, r1) };
    let at = |line: i32, pos: i32| if series_in_rows { (line, pos) } else { (pos, line) };
    let get = |line: i32, pos: i32| {
        let (r, c) = at(line, pos);
        value(r, c)
    };
    let corner = get(lines0, pos0);
    // Bubble: an odd number of lines starts with x, then pairs of y and size.
    let bubble = kind == ChartKind::Bubble;
    let bubble_x = bubble && lines1 > lines0 && (lines1 - lines0) % 2 == 0;
    // Text x values without a header must not make the first row one.
    let names_from = if bubble_x { lines0 + 1 } else { lines0 };
    let names_present = given.1 && pos1 > pos0 || (names_from..=lines1).any(|l| is_label(&get(l, pos0)));
    let mut categories_present = given.0 && lines1 > lines0
        || (pos0..=pos1).skip(1).any(|p| is_label(&get(lines0, p)))
        || (matches!(corner, Scalar::Empty) && names_present && lines1 > lines0);
    if kind == ChartKind::Scatter && lines1 > lines0 {
        // Scatter: the first line holds the x values.
        categories_present = true;
    }
    if bubble {
        categories_present = bubble_x;
    }
    if kind.derived() && lines1 == lines0 {
        // One line is the values, even with a text among them.
        categories_present = false;
    }
    // Excel's stock charts take exactly their series, and one line of
    // categories (often dates, which are numbers) before them.
    if let Some(n) = kind.stock_series() {
        let lines = (lines1 - lines0 + 1) as usize;
        if lines == n || lines == n + 1 {
            categories_present = lines == n + 1;
        }
    }
    let first_pos = if names_present { pos0 + 1 } else { pos0 };
    let first_line = if categories_present { lines0 + 1 } else { lines0 };

    let categories: Vec<String>;
    let mut x_values = None;
    let mut categories_ref = None;
    if categories_present {
        categories = (first_pos..=pos1).map(|p| {
            // A histogram counts values and does not show their labels.
            if kind == ChartKind::Histogram { return String::new(); }
            let (r, c) = at(lines0, p);
            text(r, c)
        }).collect();
        // Text among the x values of a bubble chart: they count 1, 2, 3…
        let text_x = bubble && (first_pos..=pos1).any(|p| is_label(&get(lines0, p)));
        if kind == ChartKind::Scatter || (bubble && !text_x) {
            x_values = Some((first_pos..=pos1).map(|p| number(&get(lines0, p))).collect());
        }
        categories_ref = Some((at(lines0, first_pos), at(lines0, pos1)));
    } else {
        categories = (first_pos..=pos1).map(|i| (i - first_pos + 1).to_string()).collect();
    }

    let mut series = Vec::new();
    for line in (first_line..=lines1).step_by(if bubble { 2 } else { 1 }) {
        let (name, name_ref) = if names_present {
            let (r, c) = at(line, pos0);
            (text(r, c), Some((r, c)))
        } else {
            (format!("계열{}", line - first_line + 1), None)
        };
        series.push(Series {
            name,
            name_ref,
            values: (first_pos..=pos1).map(|p| number(&get(line, p))).collect(),
            values_ref: (at(line, first_pos), at(line, pos1)),
            sizes: match bubble {
                false => Vec::new(),
                true if line < lines1 => (first_pos..=pos1).map(|p| number(&get(line + 1, p))).collect(),
                true => vec![Some(1.0); (first_pos..=pos1).count()],
            },
            sizes_ref: (bubble && line < lines1).then(|| (at(line + 1, first_pos), at(line + 1, pos1))),
        });
    }
    let title = if !title.is_empty() {
        title.to_string()
    } else if series.len() == 1 && names_present {
        series[0].name.clone()
    } else {
        String::new()
    };
    ChartData { title, categories, x_values, categories_ref, series, sheet, hidden_series: Vec::new(), hidden_points: Vec::new(), first_point: (first_pos - pos0) as usize, waterfall: None, boxes: None, error_bars: Vec::new(), tree: None, note: None, look: None, pivot: None, theme: Vec::new() }
}

// ---------------------------------------------------------------- pivot tables

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aggregate {
    Sum,
    Count,
    Average,
    Max,
    Min,
    /// Distinct values, a blank counting as one more (DAX `DISTINCTCOUNT`).
    /// Data model pivots only, like Excel's "Distinct Count".
    CountDistinct,
}

impl Aggregate {
    pub fn label(self) -> &'static str {
        match self {
            Aggregate::Sum => "합계",
            Aggregate::Count => "개수",
            Aggregate::Average => "평균",
            Aggregate::Max => "최대",
            Aggregate::Min => "최소",
            Aggregate::CountDistinct => "고유 개수",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PivotValue {
    /// The column (`table[column]` in a data model pivot); for a measure, its name.
    pub field: String,
    pub agg: Aggregate,
    /// A data model measure shown instead of `agg` over `field`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measure: Option<String>,
    /// 값 표시 형식: what the cells show instead of the value itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_as: Option<ShowAs>,
}

/// Excel's "Show Values As" of a pivot value.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind")]
pub enum ShowAs {
    /// 총합계 비율.
    PercentOfTotal,
    /// 열 합계 비율.
    PercentOfColumn,
    /// 행 합계 비율.
    PercentOfRow,
    /// 상위 행 합계 비율: of the total of the group the row is in.
    PercentOfParentRow,
    /// 상위 열 합계 비율: of the total of the group the column is in, which
    /// with CellX's single column field is the row's total.
    PercentOfParentColumn,
    /// 누계 along a row or column field.
    RunningTotal { field: String },
}

impl ShowAs {
    pub fn is_percent(&self) -> bool {
        !matches!(self, ShowAs::RunningTotal { .. })
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind")]
pub enum PivotSource {
    /// A range with a header row on a sheet, e.g. `Sheet1!A1:F500`.
    Range { range: String },
    /// A data sheet (DuckDB table).
    Table { name: String },
    /// The data model: data sheets joined along their relationships. Every
    /// field is `table[column]` (`'table name'[column]` also reads).
    Model,
}

/// Splits a data model field `table[column]` (or `'table'[column]`, with `''`
/// for a quote and `]]` for a bracket, as in DAX) into its table and column.
pub fn parse_model_field(field: &str) -> Option<(String, String)> {
    let s = field.trim();
    let (table, rest) = if let Some(body) = s.strip_prefix('\'') {
        let mut table = String::new();
        let mut chars = body.char_indices().peekable();
        let mut end = None;
        while let Some((i, c)) = chars.next() {
            if c == '\'' {
                if matches!(chars.peek(), Some((_, '\''))) {
                    chars.next();
                    table.push('\'');
                } else {
                    end = Some(i + 1);
                    break;
                }
            } else {
                table.push(c);
            }
        }
        (table, &body[end?..])
    } else {
        let open = s.find('[')?;
        (s[..open].trim().to_string(), &s[open..])
    };
    let inner = rest.trim_start().strip_prefix('[')?.strip_suffix(']')?;
    if inner.replace("]]", "").contains(']') {
        return None;
    }
    let column = inner.replace("]]", "]");
    if table.is_empty() || column.is_empty() {
        return None;
    }
    Some((table, column))
}

/// `table[column]`, quoting the table when it is not a plain name.
pub fn model_field(table: &str, column: &str) -> String {
    let plain = table.chars().all(|c| c.is_alphanumeric() || c == '_');
    let t = if plain { table.to_string() } else { format!("'{}'", table.replace('\'', "''")) };
    format!("{t}[{}]", column.replace(']', "]]"))
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PivotDef {
    pub id: u32,
    pub source: PivotSource,
    pub rows: Vec<String>,
    pub columns: Option<String>,
    pub values: Vec<PivotValue>,
    /// 계산 필드: fields with a formula over the source's fields, used as
    /// values by their name (never in data model pivots, which have measures).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calculated: Vec<PivotCalcField>,
    /// Output position.
    pub sheet: u32,
    pub row: i32,
    pub col: i32,
    /// Size of the last output (rows, columns), cleared on refresh.
    #[serde(default)]
    pub extent: (i32, i32),
    /// Only rows whose field holds one of the listed values (like Excel's report filter).
    #[serde(default)]
    pub filters: Vec<PivotFilter>,
    /// Row or column fields holding dates, grouped by year, quarter or month.
    #[serde(default)]
    pub date_groups: Vec<PivotDateGroup>,
    /// Date fields kept to a period (시간 표시 막대).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub periods: Vec<crate::timeline::PivotPeriod>,
    /// Row order by a value's row total instead of by label.
    #[serde(default)]
    pub sort: Option<PivotSort>,
    /// Keep only the first this many rows (after sorting).
    #[serde(default)]
    pub top: Option<u32>,
    /// 소계: the row fields whose groups show one. A field that is not there,
    /// or the last row field, has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtotals: Vec<PivotSubtotal>,
    /// 접기: the collapsed items of the row fields.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed: Vec<crate::pivot_drill::PivotCollapse>,
    /// What each row and column of an Excel pivot table's cells stands for
    /// (its `rowItems` and `colItems`), while they are still the cells read
    /// from an xlsx file (CellX lays them out again when it refreshes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excel_items: Option<ironcalc_base::PivotLayout>,
    /// What GETPIVOTDATA reads: `excel_items`, or the layout of the cells
    /// CellX wrote. Not saved: worked out again when a project opens.
    #[serde(skip)]
    pub lookup: Option<std::sync::Arc<ironcalc_base::PivotLayout>>,
}

impl PivotDef {
    /// The calculated field a value shows, by its place in `calculated`.
    pub fn calculated_of(&self, v: &PivotValue) -> Option<usize> {
        let name = v.field.to_lowercase();
        self.calculated.iter().position(|c| c.name.to_lowercase() == name)
    }

    /// The name a field shows in the pivot's headings and that GETPIVOTDATA
    /// finds it by: the field itself, or for a data model pivot its column,
    /// unless another table's field in the pivot has a column of that name
    /// (then `table[column]`).
    pub fn field_label(&self, field: &str) -> String {
        if !matches!(self.source, PivotSource::Model) {
            return field.to_string();
        }
        let Some((table, column)) = parse_model_field(field) else { return field.to_string() };
        let clash = self
            .rows
            .iter()
            .chain(self.columns.iter())
            .chain(self.values.iter().map(|v| &v.field))
            .chain(self.filters.iter().map(|f| &f.field))
            .filter_map(|f| parse_model_field(f))
            .any(|(t, c)| c.eq_ignore_ascii_case(&column) && !t.eq_ignore_ascii_case(&table));
        if clash {
            field.to_string()
        } else {
            column
        }
    }

    /// A value's heading: "합계 : 금액".
    pub fn value_label(&self, v: &PivotValue) -> String {
        if let Some(m) = &v.measure {
            return m.clone();
        }
        format!("{} : {}", v.agg.label(), self.field_label(&v.field))
    }

    /// The headings of all values. The same value twice (as itself and as a
    /// percentage, say) gets a number at the end, as in Excel: "합계 : 금액2".
    pub fn value_labels(&self) -> Vec<String> {
        let plain: Vec<String> = self.values.iter().map(|v| self.value_label(v)).collect();
        let mut out: Vec<String> = Vec::new();
        for (i, label) in plain.iter().enumerate() {
            let mut name = label.clone();
            let mut n = 2;
            while out.contains(&name) || (n > 2 && plain[i + 1..].contains(&name)) {
                name = format!("{label}{n}");
                n += 1;
            }
            out.push(name);
        }
        out
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PivotFilter {
    pub field: String,
    /// Values as their text; a row passes when its value is one of them.
    pub values: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateGroup {
    Year,
    Quarter,
    Month,
    YearMonth,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PivotDateGroup {
    pub field: String,
    pub group: DateGroup,
}

/// The subtotals of a row field's groups.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PivotSubtotal {
    pub field: String,
    /// 그룹 상단에 표시; otherwise below the group.
    #[serde(default)]
    pub top: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct PivotSort {
    /// Index into `values`.
    pub value: usize,
    pub descending: bool,
}
