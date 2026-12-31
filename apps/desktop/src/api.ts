// Typed wrappers around the Tauri commands in src-tauri/src/commands.rs.
import { invoke } from "@tauri-apps/api/core";
import { withSheetGroup } from "./sheetGroup";
import { getActiveLocale, hasOwnTranslation, tr } from "./i18n";

export type Scalar =
  | { t: "Empty" }
  | { t: "Number"; v: number }
  | { t: "Text"; v: string }
  | { t: "Bool"; v: boolean }
  | { t: "Error"; v: string };

/** Why Excel would refuse a typed formula (see `Workbook::formula_problem`). */
/** 함수 인수 창의 미리 보기 결과. */
export type FormulaPreview = { kind: "value"; text: string; error: boolean } | { kind: "invalid" } | { kind: "skipped" };

export type FormulaProblem = { kind: "syntax" } | { kind: "too_many"; function: string } | { kind: "too_few"; function: string };

export interface BorderView {
  style: string;
  color: string;
}

export interface CellStyleInfo {
  name: string;
  /** Korean name of a built-in style; null for others. */
  label: string | null;
  section: string;
  custom: boolean;
  preview: {
    fill: string | null;
    color: string | null;
    bold: boolean;
    italic: boolean;
    underline: boolean;
    size: number;
    border_top: string | null;
    border_bottom: string | null;
    border_left: string | null;
  };
}

export interface CellStyleGallery {
  styles: CellStyleInfo[];
  /** The style of the active cell. */
  active: string;
}

export interface CellStyle extends StyleExtras {
  bold?: boolean;
  italic?: boolean;
  underline?: boolean;
  strike?: boolean;
  color?: string;
  fill?: string;
  align?: "left" | "right" | "center" | "fill" | "justify" | "centerContinuous" | "distributed";
  valign?: "top" | "center" | "justify" | "distributed";
  wrap?: boolean;
  font?: string;
  size?: number;
  border_top?: BorderView;
  border_right?: BorderView;
  border_bottom?: BorderView;
  border_left?: BorderView;
  /** Conditional formatting data bar. */
  bar?: { value: number; axis: number; color: string; negative: string; gradient: boolean; show_value: boolean };
  /** Conditional formatting icon or rating. */
  icon?: { name: string; color: string; count: number; max: number; show_value: boolean };
}

/** The font of a part of a text, as the file has it. */
export interface RunFont {
  b?: boolean;
  i?: boolean;
  u?: boolean;
  u_kind?: "single" | "double" | "singleAccounting" | "doubleAccounting";
  strike?: boolean;
  sz?: number;
  /** `#RRGGBB`, or a theme color as `[index, tint]`. */
  color?: string | [number, number] | null;
  vert_align?: "baseline" | "superscript" | "subscript";
  name?: string;
  family?: number;
  charset?: number;
  scheme?: string;
  effects?: Record<string, boolean>;
}

/** A part of a cell's text (서식 있는 텍스트). No font: the cell's own. */
export interface TextRun {
  text: string;
  font?: RunFont;
  /** The font's color as `#RRGGBB`. */
  color?: string;
}

/** The parts of a cell's format that few cells have (`cell_format.rs`). */
export interface StyleExtras {
  underline_kind?: "double" | "singleAccounting" | "doubleAccounting";
  vert_align?: "superscript" | "subscript";
  /** As in the file: 0 to 90 up, 91 to 180 = 90 minus the degrees down, 255 stacked. */
  rotation?: number;
  indent?: number;
  shrink?: boolean;
  /** 1 = left to right, 2 = right to left. */
  reading_order?: number;
  justify_last?: boolean;
  pattern?: { name: string; color: string; bg?: string };
  gradient?: { path?: boolean; degree: number; inner?: [number, number, number, number]; stops: [number, string][] };
  diagonal?: BorderView;
  diagonal_up?: boolean;
  diagonal_down?: boolean;
}

export interface CommentEntry {
  id: string;
  author: string;
  /** UTC, ISO 8601 (empty when the file has none). */
  date: string;
  text: string;
}

export interface CommentThread {
  sheet: number;
  row: number;
  col: number;
  resolved: boolean;
  /** The comment first, then the replies. */
  entries: CommentEntry[];
}

export interface Memo {
  row: number;
  col: number;
  text: string;
  author: string;
}

export type ChartKind = "Column" | "Bar" | "Line" | "Pie" | "Doughnut" | "Area" | "Scatter" | "Radar" | "Histogram" | "Waterfall" | "Bubble" | "BoxPlot" | "StockHlc" | "StockOhlc" | "StockVhlc" | "StockVohlc" | "Funnel" | "Treemap";

/** Bins of a histogram: automatic (Scott's rule), or a chosen width or number. */
export type HistogramBins = "Auto" | { Width: number } | { Count: number };

/** `#RRGGBB` colors of a waterfall's bars. */
export interface WaterfallColors {
  up: string;
  down: string;
  total: string;
}

export interface ChartAnchor {
  row: number;
  col: number;
  dx: number;
  dy: number;
  width: number;
  height: number;
  /** 「개체 인쇄」 is off. */
  no_print?: boolean;
}

export interface RecoveredFile {
  id: string;
  original: string | null;
  name: string;
  /** Seconds since 1970. */
  saved_at: number;
}

/** A range a trace arrow starts or ends at (1-based, inclusive). */
export interface TraceArea {
  sheet: number;
  row1: number;
  col1: number;
  row2: number;
  col2: number;
}

/** A rule of 오류 검사, named as in xlsx `ignoredError`. */
export type ErrorRule =
  | "evalError"
  | "calculatedColumn"
  | "formula"
  | "formulaRange"
  | "numberStoredAsText"
  | "twoDigitTextYear"
  | "unlockedFormula"
  | "emptyCellReference";

export interface CellError {
  row: number;
  col: number;
  rule: ErrorRule;
  fix: string | null;
}

/** One step of 수식 계산: `text` marks the next part with \u0002 … \u0003. */
export interface EvalStep {
  text: string;
  value: string;
  /** The cell the marked part refers to (들어가기). */
  target?: StepTarget | null;
}

export interface StepTarget {
  sheet: number;
  row: number;
  col: number;
  /** What the cell holds, when that is not a formula. */
  constant: string | null;
}

export interface FormulaNode {
  id: string;
  sheet: number;
  row: number;
  col: number;
  formula: string;
}

export interface FormulaEdge {
  from: string;
  to: string;
}

export interface FormulaDependencyGraph {
  nodes: FormulaNode[];
  edges: FormulaEdge[];
  truncated: boolean;
}

export type ShapeKind =
  | "rect"
  | "roundRect"
  | "ellipse"
  | "triangle"
  | "diamond"
  | "rightArrow"
  | "pentagon"
  | "line"
  | "arrow"
  | "textBox";

export interface Shape {
  id: number;
  sheet: number;
  name: string;
  kind: ShapeKind;
  anchor: ChartAnchor;
  fill: string | null;
  line: string | null;
  line_width: number;
  text: string;
  text_color: string;
  font_size: number;
  bold: boolean;
  align: "l" | "ctr" | "r";
  valign: "t" | "ctr" | "b";
  flip_v: boolean;
  flip_h: boolean;
}

export type SparkKind = "line" | "column" | "winLoss";

export interface SparklineGroup {
  id: number;
  sheet: number;
  kind: SparkKind;
  color: string;
  negative_color: string;
  markers: boolean;
  high_low: boolean;
  items: { row: number; col: number; range: string }[];
}

export interface SparklineView {
  group: number;
  row: number;
  col: number;
  kind: SparkKind;
  color: string;
  negative_color: string;
  markers: boolean;
  high_low: boolean;
  values: (number | null)[];
}

export interface Slicer {
  id: number;
  sheet: number;
  name: string;
  caption: string;
  /** Empty for a pivot slicer. */
  table: string;
  /** The table's column, or the pivot's field. */
  column: string;
  anchor: ChartAnchor;
  columns: number;
  /** The pivot table it filters, instead of a table. */
  pivot?: number | null;
  linked_pivots?: number[];
  /** A 시간 표시 막대 instead of buttons. */
  timeline?: Timeline;
}

export type TimeLevel = "Years" | "Quarters" | "Months" | "Days";

export interface Timeline {
  level: TimeLevel;
  header: boolean;
  selection_label: boolean;
  level_picker: boolean;
  scrollbar: boolean;
}

export interface TimelineView {
  from: string | null;
  to: string | null;
  /** First and last date of the field's data. */
  min: string | null;
  max: string | null;
}

export interface SlicerView {
  timeline?: TimelineView;
  slicer: Slicer;
  items: { text: string; selected: boolean; available: boolean }[];
  filtered: boolean;
}

/** A watched cell (조사식): sheet index, 1-based row and column. */
export interface Watch {
  sheet: number;
  row: number;
  col: number;
}

export interface WatchView extends Watch {
  sheet_name: string;
  cell: string;
  name: string;
  value: string;
  formula: string;
}

export interface ForecastInfo {
  points: number;
  filled: number;
  is_date: boolean;
  last: string;
  end: string;
  /** Season length found; 1: none. */
  season: number;
}

export interface ForecastOptions {
  timeline: string;
  values: string;
  end: string;
  confidence: number;
  /** `null`: found in the data; 0: no season. */
  seasonality: number | null;
}

export interface Scenario {
  sheet: number;
  name: string;
  comment: string;
  cells: [number, number, string][];
}

export interface Picture {
  id: number;
  sheet: number;
  name: string;
  mime: string;
  anchor: ChartAnchor;
  /** Width ÷ height of the image itself. */
  ratio: number;
  /** 연결된 그림: the cells it shows (`Sheet2!$A$1:$B$2`), or `#REF!`. */
  link?: string | null;
}

export type ChartGrouping = "Clustered" | "Stacked" | "Percent";

export interface Chart {
  id: number;
  sheet: number;
  kind: ChartKind;
  title: string;
  range: string;
  series_in_rows: boolean;
  legend: boolean;
  trendline?: boolean;
  /** Per-series chart kind; absent entries inherit `kind`. */
  series_kinds?: (ChartKind | null)[];
  /** Zero-based series indexes drawn on the secondary value axis. */
  secondary_axis_series?: number[];
  secondary_axis_min?: number | null;
  secondary_axis_max?: number | null;
  /** 숨겨진 셀 데이터 표시 (xlsx plotVisOnly 0). */
  show_hidden?: boolean;
  /** 묶은/누적/100% 누적: series of the chart's own kind only. */
  grouping?: ChartGrouping;
  /** 데이터 레이블: the value next to every point. */
  data_labels?: boolean;
  /** Title of the category (or X) axis; empty: none. */
  category_axis_title?: string;
  /** Title of the primary value axis; empty: none. */
  value_axis_title?: string;
  bins?: HistogramBins;
  /** Totals of a waterfall, as positions from the start of `range` (header included). */
  totals?: number[];
  waterfall_colors?: WaterfallColors;
  /** Box plot quartiles with the median included (off: excluded, Excel's default). */
  quartile_inclusive?: boolean;
  error_bars?: ErrorBars[];
  /** 피벗 차트: the pivot table it shows; `range` then follows the pivot. */
  pivot?: number | null;
  format?: ChartFormat | null;
  anchor: ChartAnchor;
}

export type ErrorDirection = "Both" | "Plus" | "Minus";
export type ErrorAmount = "Fixed" | "Percent" | "StdDev" | "StdError" | "Custom";

/** 오차 막대 of one series; `x`: along the X axis (scatter and bubble). */
export interface ErrorBars {
  series: number;
  x: boolean;
  direction: ErrorDirection;
  no_cap: boolean;
  amount: ErrorAmount;
  /** Fixed value, percentage or multiplier of the standard deviation. */
  value: number;
  /** Custom amounts: a range or `{1,2}`. */
  plus: string;
  minus: string;
}

/** Error bars as the core measured them. */
export interface DrawnErrorBars {
  series: number;
  x: boolean;
  cap: boolean;
  /** Where every bar is centred; null: at its own point. */
  center: number | null;
  plus: (number | null)[];
  minus: (number | null)[];
}

/** A group or item of a treemap; `others` counts the small items summed in one. */
export interface TreeNode {
  label: string;
  value: number;
  others?: number;
  children?: TreeNode[];
}

export interface ChartData {
  title: string;
  categories: string[];
  x_values: (number | null)[] | null;
  series: { name: string; values: (number | null)[]; sizes?: (number | null)[] }[];
  sheet: number;
  /** Series and points in hidden rows or columns, left out of the chart. */
  hidden_series?: number[];
  hidden_points?: number[];
  /** Cells of the range before the first point. */
  first_point?: number;
  /** The bars of a waterfall, one for each category. */
  waterfall?: { from: number; to: number; total: boolean }[] | null;
  /** The boxes of a box plot: for each series, one for each category. */
  boxes?: (BoxStats | null)[][] | null;
  error_bars?: DrawnErrorBars[];
  /** Formatting of the xlsx file the chart came from. */
  look?: ChartLook | null;
  /** The rectangles of a treemap, largest first. */
  tree?: TreeNode[] | null;
  /** What the core tells about the data (`stock_count`, `stock_order`, `negative`). */
  note?: string | null;
  /** A pivot chart: the labels of each row field, outermost first, when there are several. */
  pivot?: { levels: string[][] } | null;
  /** Theme colors of the workbook: bg1, tx1, bg2, tx2, accent1 to accent6. */
  theme?: string[];
}

/** Colors as `#RRGGBB`, or `none` where the file turns them off. */
export interface SeriesLook {
  fill?: string;
  line?: string;
  /** In pixels. */
  line_width?: number;
  marker?: string;
  /** A dash of the file format (`sysDot`, `dash`...); solid when absent. */
  dash?: string;
  /** Shape of the markers, when one is set. */
  symbol?: string;
  /** Of the markers, in points. */
  size?: number;
  /** Its data labels, when the file or 차트 서식 says how. */
  labels?: LabelLook;
  /** Points with a formatting of their own, by index. */
  points?: Record<number, SeriesLook>;
}

export interface AxisLook {
  min?: number;
  max?: number;
  step?: number;
  /** A number format of the axis itself, not the one of the cells. */
  format?: string;
  /** The base of a logarithmic scale. */
  log?: number;
  reversed?: boolean;
  hidden?: boolean;
  /** Gridlines unlike those drawn without any formatting. */
  major_grid?: GridLook;
  minor_grid?: GridLook;
  text?: TextLook;
  /** Of the axis title. */
  title?: TextLook;
}

export interface TextLook {
  /** In points. */
  size?: number;
  color?: string;
  bold?: boolean;
}

export interface LabelLook {
  value: boolean;
  category?: boolean;
  series?: boolean;
  percent?: boolean;
  /** Of the file format: `ctr`, `inEnd`, `outEnd`, `t`... */
  position?: string;
  format?: string;
  separator?: string;
  text?: TextLook;
}

export interface AreaLook {
  fill?: string;
  line?: string;
  /** In pixels. */
  line_width?: number;
  dash?: string;
}

export interface GridLook {
  show: boolean;
  color?: string;
  /** In pixels. */
  width?: number;
  dash?: string;
}

export interface ChartLook {
  /** For each series of the chart data. */
  series: (SeriesLook | null)[];
  value_axis: AxisLook;
  /** The category axis, or the X axis of scatter and bubble charts. */
  x_axis: AxisLook;
  /** Of the bars, in %, when not the default. */
  gap_width?: number;
  overlap?: number;
  /** `t`, `l`, `r` or `tr`; the bottom when absent. */
  legend_position?: string;
  legend?: TextLook;
  title?: TextLook;
  /** Of kinds whose labels are not kept by series. */
  labels?: LabelLook;
  chart_area?: AreaLook;
  plot_area?: AreaLook;
}

/** A setting of 차트 서식: a value, or "Auto" to undo the file's own. */
export type FormatSet<T> = T | "Auto";

/** Colors: `none`, `#RRGGBB` or a theme color (`accent1`, `accent1+40`, `accent1-25`). */
export interface SeriesFormat {
  /** Of the markers in kinds drawn with lines. */
  fill?: FormatSet<string>;
  line?: FormatSet<string>;
  /** In points. */
  width?: FormatSet<number>;
  dash?: FormatSet<string>;
  symbol?: FormatSet<string>;
  size?: FormatSet<number>;
  points?: Record<number, SeriesFormat>;
}

export interface GridFormat {
  show?: boolean;
  color?: FormatSet<string>;
  /** In points. */
  width?: FormatSet<number>;
  dash?: FormatSet<string>;
}

export interface AxisFormat {
  min?: FormatSet<number>;
  max?: FormatSet<number>;
  step?: FormatSet<number>;
  format?: FormatSet<string>;
  log?: FormatSet<number>;
  reversed?: boolean;
  hidden?: boolean;
  major_grid?: GridFormat;
  minor_grid?: GridFormat;
  text?: TextFormat;
  title?: TextFormat;
}

export interface TextFormat {
  /** In points. */
  size?: FormatSet<number>;
  color?: FormatSet<string>;
  bold?: boolean;
}

export interface LabelFormat {
  value?: boolean;
  category?: boolean;
  series?: boolean;
  percent?: boolean;
  position?: FormatSet<string>;
  format?: FormatSet<string>;
  text?: TextFormat;
}

export interface AreaFormat {
  fill?: FormatSet<string>;
  line?: FormatSet<string>;
  /** In points. */
  width?: FormatSet<number>;
  dash?: FormatSet<string>;
}

/** What the user set in 차트 서식; what is absent stays as the file has it. */
export interface ChartFormat {
  /** 서식 다시 설정: the formatting of the file is left out. */
  reset?: boolean;
  series?: Record<number, SeriesFormat>;
  gap_width?: FormatSet<number>;
  overlap?: FormatSet<number>;
  category_axis?: AxisFormat;
  value_axis?: AxisFormat;
  legend_position?: string;
  legend?: TextFormat;
  title?: TextFormat;
  labels?: LabelFormat;
  chart_area?: AreaFormat;
  plot_area?: AreaFormat;
}

export interface BoxStats {
  q1: number;
  median: number;
  q3: number;
  mean: number;
  low: number;
  high: number;
  outliers: number[];
}

/** "CountDistinct" works only in data model pivots. */
export type Aggregate = "Sum" | "Count" | "Average" | "Max" | "Min" | "CountDistinct";
export type PivotSource = { kind: "Range"; range: string } | { kind: "Table"; name: string } | { kind: "Model" };

/** 값 표시 형식; `field` is the row or column field a running total runs along. */
export type ShowAs = { kind: "PercentOfTotal" | "PercentOfColumn" | "PercentOfRow" | "PercentOfParentRow" | "PercentOfParentColumn" } | { kind: "RunningTotal"; field: string };

/** A field with a formula over the sums of the source's fields; the formula has no leading `=`. */
export interface PivotCollapse { field: string; items: string[] }
export type PivotCollapseChange =
  | { kind: "Item"; field: string; item: string; collapsed: boolean }
  | { kind: "Field"; field: string; collapsed: boolean }
  | { kind: "All"; collapsed: boolean };
export interface PivotCell { pivot: number; kind: "value" | "label" | "other"; field: string | null; item: string | null; expandable: boolean; collapsed: boolean; groups: boolean }
export interface PivotToggle { pivot: number; row: number; col: number; field: string; item: string; collapsed: boolean }
export type PivotDrill =
  | { kind: "Sheet"; sheet: number; rows: number }
  | { kind: "Table"; name: string; rows: number }
  | { kind: "TooLarge"; rows: number; limit: number; data_sheet: boolean };
export interface PivotCalcField { name: string; formula: string }

export interface PivotDef {
  id: number;
  source: PivotSource;
  rows: string[];
  columns: string | null;
  /** `measure` shows a data model measure; `field` is then its name. */
  values: { field: string; agg: Aggregate; measure?: string | null; show_as?: ShowAs | null }[];
  /** 계산 필드, used as values by their name (not in data model pivots). */
  calculated?: PivotCalcField[];
  /** 접기: the collapsed items of the row fields. */
  collapsed?: PivotCollapse[];
  sheet: number;
  row: number;
  col: number;
  extent: [number, number];
  /** Only rows whose field holds one of the values. */
  filters?: { field: string; values: string[] }[];
  /** Date fields grouped by year, quarter or month. */
  date_groups?: { field: string; group: DateGroup }[];
  /** Date fields kept to a period (시간 표시 막대). */
  periods?: { field: string; from: string; to: string }[];
  /** Row fields whose groups have a subtotal, above or below them (not the last row field). */
  subtotals?: { field: string; top?: boolean }[];
  /** Rows ordered by a value's row total instead of by label. */
  sort?: { value: number; descending: boolean } | null;
  /** Keep only the first this many rows. */
  top?: number | null;
}
export type DateGroup = "Year" | "Quarter" | "Month" | "YearMonth";

/** A named data model aggregate (a DAX subset). `table` is its home table. */
export interface Measure { name: string; table: string; expression: string; decimals: number | null }

export type CardAggregate = "sum" | "count" | "count_distinct" | "average" | "min" | "max";
export type DashboardWidget =
  | {
      type: "card"; title: string; table: string; column: string | null; aggregate: CardAggregate;
      filter?: { column: string; values: string[] } | null; prefix?: string; suffix?: string; decimals?: number;
      /** A data model measure shown instead of `aggregate` over `column`. */
      measure?: string | null;
    }
  | { type: "chart"; chart_id: number }
  | { type: "pivot"; pivot_id: number };
export interface DashboardItem { widget: DashboardWidget; span: number }
export type DashboardFilter =
  | { type: "values"; column: string; values: string[] }
  | { type: "range"; kind: "date" | "number"; column: string; from?: string | null; to?: string | null };
export interface Dashboard { id: number; name: string; items: DashboardItem[]; filters?: DashboardFilter[] }
export type DashboardItemView =
  | { type: "card"; title: string; value: number | null; text: string; unapplied_filters?: string[];
      mismatched_filters?: string[]; partial_filters?: string[] }
  | { type: "chart"; chart_id: number; title: string }
  | { type: "pivot"; title: string; cells: string[][] }
  | { type: "missing"; message: string };

export type PasteWhat =
  | "All" | "Formulas" | "Values" | "Formats" | "ColumnWidths" | "AllExceptBorders"
  | "FormulasAndNumberFormats" | "ValuesAndNumberFormats" | "Comments" | "Validation" | "Link";
export type PasteOp = "None" | "Add" | "Subtract" | "Multiply" | "Divide";
/** A table read from the HTML on the clipboard (values only, never formulas). */
export interface PasteCell {
  r: number;
  c: number;
  text: string;
  number?: number;
  date?: boolean;
  boolean?: boolean;
  num_fmt?: string;
  bold?: boolean;
  italic?: boolean;
  underline?: boolean;
  strike?: boolean;
  wrap?: boolean;
  color?: string;
  fill?: string;
  align?: string;
  link?: string;
}
export interface PasteTable {
  rows: number;
  cols: number;
  cells: PasteCell[];
  merges: { r: number; c: number; h: number; w: number }[];
}
export interface PasteSpecial {
  what: PasteWhat;
  op: PasteOp;
  skip_blanks: boolean;
  transpose: boolean;
}

/** A fill or font colour. `null`: no fill, the automatic font colour. Missing: not picked yet. */
export interface ColorKey {
  font: boolean;
  color?: string | null;
}

/** The colours a column shows, conditional formatting included. */
export interface ColumnColors {
  fills: (string | null)[];
  fonts: (string | null)[];
  more: boolean;
}

export interface SortKey {
  col: number;
  descending: boolean;
  /** Sort by this colour: on top, or at the bottom with `descending`. */
  color?: ColorKey;
  /** 사용자 지정 목록: its entries come first, in its order (reversed with `descending`). */
  list?: string[];
}

export interface FindMatch {
  sheet: number;
  row: number;
  col: number;
  value: string;
  formula: string | null;
}

export interface FindAllPage {
  total: number;
  items: FindMatch[];
}

export type FilterOp =
  | "Equal"
  | "NotEqual"
  | "GreaterThan"
  | "GreaterThanOrEqual"
  | "LessThan"
  | "LessThanOrEqual"
  | "Contains"
  | "NotContains"
  | "BeginsWith"
  | "EndsWith";

export interface SheetColumnFilter {
  col: number;
  values: string[] | null;
  conditions: { op: FilterOp; value: string }[];
  and: boolean;
  color?: ColorKey;
}

export interface AutoFilter {
  sheet: number;
  range: Range;
  columns: SheetColumnFilter[];
  /** The last sort of the range, which 다시 적용 runs again. */
  sort?: { keys: SortKey[] };
}

export interface FilterValue {
  text: string;
  checked: boolean;
}

export type ValidationKind = "Any" | "WholeNumber" | "Decimal" | "List" | "Date" | "Time" | "TextLength" | "Custom";
export type ValidationOp =
  | "Between"
  | "NotBetween"
  | "Equal"
  | "NotEqual"
  | "GreaterThan"
  | "LessThan"
  | "GreaterThanOrEqual"
  | "LessThanOrEqual";
export type ErrorStyle = "Stop" | "Warning" | "Information";

export interface Validation {
  sheet: number;
  range: string;
  kind: ValidationKind;
  op: ValidationOp;
  formula1: string;
  formula2: string;
  allow_blank: boolean;
  in_cell_dropdown: boolean;
  show_input: boolean;
  input_title: string;
  input_message: string;
  show_error: boolean;
  error_style: ErrorStyle;
  error_title: string;
  error_message: string;
}

export interface ValidationFailure {
  style: ErrorStyle;
  title: string;
  message: string;
}

export interface SplitOptions {
  delimiters: string;
  consecutive: boolean;
  qualifier: string | null;
  widths: number[] | null;
  dest_row: number;
  dest_col: number;
}

export interface NameView {
  name: string;
  scope: number | null;
  formula: string;
}

export interface LinkView {
  target: string;
  internal: boolean;
  tooltip: string | null;
}

export interface GoalSeekResult {
  found: boolean;
  value: number;
  result: number;
  iterations: number;
}

export interface OutlineView {
  rows: [number, number][];
  cols: [number, number][];
}

export type SubtotalFn = "Sum" | "Count" | "Average" | "Max" | "Min";

/** Which way cells move when others are inserted or deleted. */
export type ShiftHow = "horizontal" | "vertical" | "rows" | "columns";
export type TableEdit = "insert_before" | "insert_after" | "delete";

export interface TableView {
  name: string;
  sheet: number;
  range: Range;
  style: string;
  stripes: boolean;
  header: boolean;
  totals: boolean;
  columns: string[];
}

export interface ProtectOptions {
  format_cells: boolean;
  format_columns: boolean;
  format_rows: boolean;
  insert_rows: boolean;
  insert_columns: boolean;
  delete_rows: boolean;
  delete_columns: boolean;
  sort: boolean;
  auto_filter: boolean;
}

export interface ProtectionView {
  protected: boolean;
  has_password: boolean;
  options: ProtectOptions;
  unlocked: Range[];
}

export type FitMode = "None" | "Width" | "Page";

export interface PageSetup {
  sheet: number;
  landscape: boolean;
  fit: FitMode;
  gridlines: boolean;
  headings: boolean;
  title_rows: [number, number] | null;
  title_cols?: [number, number] | null;
  row_breaks: number[];
  col_breaks: number[];
  page_numbers: boolean;
  /** 인쇄 영역 */
  print_area: Range | null;
  /** 머리글 and 바닥글: left, center, right, with Excel's codes (&P, &N, &D, &T, &F, &A). */
  header: [string, string, string];
  footer: [string, string, string];
  /** 여백 in inches; null/absent is Excel's 「보통」. */
  margins?: PageMargins | null;
  /** Excel's paperSize code (1 Letter, 5 Legal, 8 A3, 9 A4, 11 A5, 12 B4, 13 B5); null/absent is A4. */
  paper_size?: number | null;
  /** 확대/축소 percent (10–400) when not fitting; null/absent is 100. */
  scale?: number | null;
  /** 페이지 가운데 맞춤 */
  center_h?: boolean;
  center_v?: boolean;
  /** 자동 맞춤 pages [wide, tall] (0 is automatic) when it is not what `fit` alone means. */
  fit_pages?: [number, number] | null;
  /** null/absent is 「자동」. */
  first_page_number?: number | null;
  /** 페이지 순서: over, then down. */
  over_then_down?: boolean;
  /** 첫 페이지 / 짝수·홀수 페이지를 다르게 (`header`/`footer` are then the odd pages'). */
  different_first?: boolean;
  different_odd_even?: boolean;
  first_header?: [string, string, string];
  first_footer?: [string, string, string];
  even_header?: [string, string, string];
  even_footer?: [string, string, string];
}

export interface PageMargins {
  left: number;
  right: number;
  top: number;
  bottom: number;
  header: number;
  footer: number;
}

/** IronCalc's conditional formatting rule input (tagged by `type`). */
export type CfRule = { type: string; [k: string]: unknown };
export interface CfView {
  index: number;
  range: string;
  cf_rule: { [k: string]: unknown } | string;
  priority: number;
}

export interface CellView {
  row: number;
  col: number;
  text: string;
  numeric: boolean;
  error: boolean;
  bridge: boolean;
  link?: boolean;
  style?: CellStyle;
  /** The number, when shown in the General format: fitted to the column width. */
  general?: number;
  /** The parts of a text that have their own fonts. */
  runs?: TextRun[];
  /** The cell is drawn as a checkbox: checked or not. */
  checkbox?: boolean;
}

export interface Viewport {
  cells: CellView[];
}

export interface SheetLayout {
  default_row_height: number;
  default_col_width: number;
  rows: [number, number][];
  hidden_rows: number[];
  cols: [number, number, number][];
  hidden_cols: number[];
  merges: [number, number, number, number][];
  frozen_rows: number;
  frozen_cols: number;
  show_grid_lines: boolean;
  last_row: number;
  last_col: number;
}

export interface CurrentStyle extends StyleExtras {
  bold: boolean;
  italic: boolean;
  underline: boolean;
  strike: boolean;
  font: string;
  size: number;
  align: string;
  valign: string;
  wrap: boolean;
  num_fmt: string;
  merged: boolean;
}

export interface CellDetail {
  input: string;
  text: string;
  bridge_error: string | null;
  style: CurrentStyle;
  runs?: TextRun[];
  /** The cell's font, to start a formatted part from. */
  run_font: RunFont;
}

/** The start of a data file, read with `encoding` (auto-detected unless chosen). */
export interface FilePreview {
  encoding: string;
  lines: string[];
}

/** Text encodings for CSV import and export. */
/** Files imported as spreadsheets (one worksheet becomes a data sheet). */
export const SPREADSHEET_EXTENSIONS = ["xlsx", "xlsm", "xlsb", "xls", "ods"];

export const TEXT_ENCODINGS: { value: string; label: string }[] = [
  { value: "utf-8", label: "UTF-8" },
  { value: "utf-16", label: "UTF-16" },
  { value: "cp949", label: "한국어 (CP949 / EUC-KR)" },
  { value: "shift_jis", label: "日本語 (Shift_JIS)" },
  { value: "gbk", label: "简体中文 (GBK / GB18030)" },
  { value: "big5", label: "繁體中文 (Big5)" },
  { value: "windows-1252", label: "Western (Windows-1252)" },
];

export interface RecalcStats {
  passes: number;
  bridge_calls: number;
  bridge_cache_hits: number;
  calc_ms: number;
  bridge_ms: number;
  /** The data engine results did not settle: some values may be out of date. */
  not_converged?: boolean;
}

export interface FormatChange {
  /** Style paths and values (`font.b`, `num_fmt`, …). */
  styles?: [string, string][];
  border?: { kind: string; style: string; color: string };
  locked?: boolean;
}

/** What happens to the rows or columns of the selection; `size` in pixels. */
export type LineEdit = "insert" | "delete" | "hide" | "unhide" | "fit" | { size: number };

/** 이동 옵션 (go_to_special.rs). */
export type GoToKind =
  | { kind: "constants" | "formulas"; values: { numbers: boolean; text: boolean; logicals: boolean; errors: boolean } }
  | { kind: "conditional_formats" | "validation"; same: boolean }
  | { kind: "comments" | "blanks" | "current_region" | "last_cell" | "visible_cells" | "precedents" | "dependents" };

export interface GoToResult {
  ranges: Range[];
  cells: number;
  too_many: boolean;
}

/** 홈 → 채우기 → 계열. */
export interface SeriesOptions {
  by_columns: boolean;
  kind: "linear" | "growth" | "date" | "auto_fill";
  unit: "day" | "weekday" | "month" | "year";
  /** As typed; `stop` may be a date or empty. */
  step: string;
  stop: string;
  trend: boolean;
}

export interface SeriesDefaults {
  by_columns: boolean;
  date: boolean;
  step: number;
}

export type ConsolidateFunction =
  | "sum" | "count" | "average" | "max" | "min" | "product" | "count_numbers"
  | "std_dev_sample" | "std_dev" | "var_sample" | "var";

/** 데이터 → 통합. */
export type AnalysisTool =
  | { kind: "descriptive"; summary: boolean; confidence: number | null; largest: number | null; smallest: number | null }
  | { kind: "regression"; constant_zero: boolean; confidence: number; residuals: boolean; standardized: boolean }
  | { kind: "anova_single" | "anova_two" | "f_test"; alpha: number }
  | { kind: "anova_replicated"; alpha: number; rows_per_sample: number }
  | { kind: "t_paired" | "t_equal" | "t_unequal"; alpha: number; difference: number }
  | { kind: "z_test"; alpha: number; difference: number; variance1: number; variance2: number }
  | { kind: "correlation" | "covariance" | "rank_percentile" }
  | { kind: "moving_average"; interval: number; standard_errors: boolean }
  | { kind: "exp_smoothing"; damping: number; standard_errors: boolean };
export interface AnalysisOptions {
  tool: AnalysisTool;
  input: string;
  input2: string;
  by_rows: boolean;
  labels: boolean;
  /** Top left cell of the result; a new sheet when null. */
  output: string | null;
  overwrite: boolean;
}
export interface AnalysisResult {
  /** False: the result would cover `overwritten` cells and nothing changed. */
  written: boolean;
  overwritten: number;
  sheet: number;
  range: { r0: number; c0: number; r1: number; c1: number };
  stats: RecalcStats | null;
}
export interface ConsolidateOptions {
  sources: string[];
  function: ConsolidateFunction;
  top_row: boolean;
  left_column: boolean;
}

export interface ConsolidateResult {
  range: Range;
  overwritten: number;
  unlabeled: number;
  stats: RecalcStats;
}

export interface SelectionStats {
  count: number;
  numeric_count: number;
  sum: number;
  average: number | null;
  min: number | null;
  max: number | null;
}

export type ColumnKind = "Number" | "Text" | "Bool" | "Date" | "Timestamp" | "Other";

/** A many-side key column pointing at a unique key column of another data sheet. */
export interface RelationshipKeys {
  from_table: string;
  from_column: string;
  to_table: string;
  to_column: string;
}

export interface RelationshipStatus extends RelationshipKeys {
  id: number;
  status: { state: string };
  message: string;
}

export interface ColumnInfo {
  name: string;
  sql_type: string;
  kind: ColumnKind;
}

/** One file of a combined import, with the choices its import dialog made. */
export interface CombineSource { path: string; encoding: string | null; sheet: string | null; header: boolean }

/** A data quality rule (see cellx_core::quality). */
export type QualityRule =
  | { type: "not_empty"; column: string }
  | { type: "unique"; columns: string[] }
  | { type: "range"; column: string; min: string | null; max: string | null }
  | { type: "pattern"; column: string; pattern: string }
  | { type: "allowed_values"; column: string; values: string[] }
  | { type: "outliers"; column: string; factor: number | null };
export interface QualityRuleResult { rule: QualityRule; label: string; checked: number; failed: number; examples: [number, string][] }
export interface QualityReport { table: string; rows: number; results: QualityRuleResult[]; failed_rows: number }

/** A local model's answer about a data sheet (see ai_commands.rs). */
export interface AiAnswer { answer: string; sql: string | null; columns: string[]; rows: string[][]; sql_error: string | null }

export interface TableInfo {
  name: string;
  rows: number;
  columns: ColumnInfo[];
}

/** The first rows of a user SELECT (SQL editor preview). */
export interface SqlPreview {
  columns: ColumnInfo[];
  rows: Scalar[][];
  /** More rows than were previewed (the total is not counted). */
  truncated: boolean;
  elapsed_ms: number;
}

/** DuckDB's query plan of a user SELECT. */
export interface SqlPlan {
  text: string;
  elapsed_ms: number;
}

/** A user SELECT saved as a data sheet. */
export interface SqlRun {
  table: TableInfo;
  rows: number;
  elapsed_ms: number;
}

export type TransformValue =
  | { type: "text"; value: string }
  | { type: "number"; value: number }
  | { type: "boolean"; value: boolean };

export type CompareOperator = "equal" | "not_equal" | "greater_than" | "greater_than_or_equal" | "less_than" | "less_than_or_equal";
export type FilterExpr =
  | { op: "compare"; column: string; operator: CompareOperator; value: TransformValue }
  | { op: "is_null"; column: string; negated: boolean }
  | { op: "text_match"; column: string; mode: TextMatchMode; text: string; case_sensitive: boolean }
  | { op: "and" | "or"; conditions: FilterExpr[] }
  | { op: "not"; expression: FilterExpr };

export type TextMatchMode = "contains" | "not_contains" | "starts_with" | "ends_with";
export type LetterCase = "upper" | "lower" | "proper";
/** The part of a text the extract step keeps (Excel LEFT, RIGHT, TEXTBEFORE, TEXTAFTER). */
export type TextExtract =
  | { kind: "first" | "last"; count: number }
  | { kind: "before" | "after"; delimiter: string; from_end: boolean };
/** One side of a computed column: a column or a number. */
export type Operand = { kind: "column"; name: string } | { kind: "number"; value: number };
export type ArithmeticOperator = "add" | "subtract" | "multiply" | "divide";
/** One rule of a conditional column: the first rule whose condition holds gives the row its value. */
export interface ConditionalRule { condition: FilterExpr; value: TransformValue }
export type CastType = "text" | "integer" | "big_int" | "double" | "boolean" | "date" | "timestamp";
export interface TransformSortKey { column: string; descending: boolean }
export type JoinKind = "inner" | "left";
export type WindowFunction = "row_number" | "rank" | "dense_rank" | "lag" | "lead" | "running_sum" | "moving_average" | "percent_of_total";
export type AggregateFunction = "count" | "count_distinct" | "sum" | "average" | "median" | "min" | "max";
export interface AggregateSpec { function: AggregateFunction; column: string | null; as_name: string }
export type TransformStep =
  | { type: "select_columns"; columns: string[] }
  | { type: "filter"; predicate: FilterExpr }
  | { type: "rename_column"; from: string; to: string }
  | { type: "cast_column"; column: string; target: CastType; invalid_to_null: boolean }
  | { type: "sort"; keys: TransformSortKey[] }
  | { type: "limit"; rows: number }
  | { type: "join"; table: string; left_column: string; right_column: string; kind: JoinKind; suffix: string }
  | { type: "union"; table: string; all: boolean }
  | { type: "window"; function: WindowFunction; column: string | null; partition_by: string[]; order_by: TransformSortKey[]; offset: number; as_name: string }
  | { type: "group_by"; columns: string[]; aggregates: AggregateSpec[] }
  | { type: "remove_duplicates"; columns: string[] }
  | { type: "fill_nulls"; column: string; value: TransformValue }
  | { type: "trim_column"; column: string }
  | { type: "change_case"; column: string; case: LetterCase }
  | { type: "skip"; rows: number }
  | { type: "add_index"; as_name: string; start: number; increment: number }
  | { type: "duplicate_column"; column: string; as_name: string }
  | { type: "fill_down"; columns: string[]; up: boolean }
  | { type: "remove_blank_rows"; columns: string[] }
  | { type: "extract_text"; column: string; extract: TextExtract; as_name: string | null }
  | { type: "conditional_column"; as_name: string; rules: ConditionalRule[]; default: TransformValue | null }
  | { type: "computed_column"; as_name: string; left: Operand; operator: ArithmeticOperator; right: Operand; round: number | null }
  | { type: "replace_text"; column: string; find: string; replace: string }
  | { type: "split_column"; column: string; delimiter: string; output_columns: string[]; trim: boolean }
  | { type: "merge_columns"; columns: string[]; as_name: string; separator: string; skip_nulls: boolean }
  | { type: "pivot_column"; column: string; values: string[]; value_column: string | null; function: AggregateFunction }
  | { type: "unpivot_columns"; columns: string[]; name_column: string; value_column: string; keep_nulls: boolean }
  | { type: "date_part"; column: string; part: DatePartKind; as_name: string }
  /** The user's own SELECT; the previous steps' result is the CTE `input`. `tables`: other data sheets it reads (filled on save). */
  | { type: "sql"; sql: string; tables: string[] };
export type DatePartKind = "year" | "quarter" | "month" | "day" | "weekday" | "iso_week" | "year_month" | "hour";
export interface TransformPipeline { source_table: string; steps: TransformStep[] }
export interface SavedPipeline {
  id: string;
  name: string;
  pipeline: TransformPipeline;
  last_incremental_source_rid?: number | null;
  incremental_output_table?: string | null;
  /** The Excel Power Query query this recipe was imported from. */
  power_query?: PowerQueryOrigin | null;
}
export interface PowerQueryOrigin {
  query: string;
  m_code: string;
  /** Per recipe step, the M step name(s) it came from ("" for steps CellX added). */
  step_names: string[];
  stopped_at?: string | null;
}
// 데이터 → Power Query 가져오기 (docs/design/power-query.md)
export interface PqStepView {
  names: string[];
  code: string;
  transforms: number;
}
export interface PqStoppedView {
  name: string;
  code: string;
  reason: string;
  /** Only the source's columns were missing: applying converts it again. */
  needs_columns: boolean;
}
export interface PqSourceView {
  kind: "workbook_table" | "csv" | "excel" | "database" | "query" | "unsupported";
  detail: string;
  file: string | null;
  /** The CellX connection a database source can become, and why it cannot. */
  database?: PqDatabaseDraft | null;
  database_error?: string | null;
}
export interface PqDatabaseDraft {
  engine: "sqlserver" | "postgres" | "mysql";
  server: string;
  database: string;
  query: string;
}
/** The account for a database query's connection. */
export interface PqDbLogin {
  id: string;
  server: string;
  database: string;
  user: string;
  password: string;
  tls_off: boolean;
}
export interface PqQueryView {
  name: string;
  code: string;
  load_to_sheet: boolean;
  target_table: string | null;
  load_to_data_model: boolean;
  selected: boolean;
  sheet: string;
  uses: string[];
  source: PqSourceView;
  steps: PqStepView[];
  stopped: PqStoppedView | null;
  skipped: string[];
}
export interface PqAppliedView {
  name: string;
  dependency: boolean;
  complete: boolean;
  sheet: string | null;
  source_sheet: string | null;
  rows: number | null;
  pipeline_id: string | null;
  error: string | null;
  steps: PqStepView[];
  stopped: PqStoppedView | null;
  skipped: string[];
}
// 자동 보고서 (docs/design/auto-report.md)
export type ReportRefresh = { mode: "all" } | { mode: "none" } | { mode: "only"; connectors: string[] };
export type ReportOverwrite = "replace" | "keep" | "number";
export type ReportOutput =
  | { kind: "workbook"; path: string; sheets?: string[] | null; overwrite?: ReportOverwrite; data_sheets?: boolean }
  | { kind: "data_sheet"; table: string; path: string; format: "csv" | "xlsx" | "parquet"; encoding?: string | null; overwrite?: ReportOverwrite }
  | { kind: "sheet_csv"; sheet: string; path: string; encoding?: string | null; overwrite?: ReportOverwrite };
export interface ReportPipelineRun { pipeline_id: string; output_table: string; incremental?: boolean }
export type WebhookKind = "slack" | "teams" | "json";
export interface ReportWebhook { kind: WebhookKind; credential_ref: string; when: "failure" | "always" }
export interface ReportNotify { webhook?: ReportWebhook | null }
export interface ReportSpec {
  id: string;
  name: string;
  refresh: ReportRefresh;
  on_refresh_error: "fail" | "continue";
  pipelines: ReportPipelineRun[];
  quality: "ignore" | "warn" | "fail";
  refresh_pivots: boolean;
  outputs: ReportOutput[];
  save_project: boolean;
  /** When the report runs on its own (only where it was turned on, see ScheduleStatus). */
  schedule?: ReportSchedule | null;
  notify?: ReportNotify;
}
export type ReportWeekday = "mon" | "tue" | "wed" | "thu" | "fri" | "sat" | "sun";
export type ReportRepeat = { kind: "daily" } | { kind: "weekly"; days: ReportWeekday[] };
/** Local "HH:MM" times, 1 to 24. `catch_up`: run the latest missed time of the day once. */
export interface ReportSchedule { repeat: ReportRepeat; times: string[]; catch_up?: boolean }
/** Why a schedule turned on on this computer does not run. */
export type SchedulePaused = { kind: "credentials"; message: string } | { kind: "changed" } | { kind: "removed" };
export interface ScheduleStatus {
  report_id: string;
  /** Turned on on this computer (schedules.json in the app data folder). */
  enabled: boolean;
  paused: SchedulePaused | null;
  next_run: string | null;
  auth_failures: number;
  /** Another CellX window runs the schedules. */
  other_app: boolean;
}
/** What to register with the OS task scheduler (the app registers nothing). */
export interface OsTaskInfo {
  files: { name: string; content: string }[];
  commands: string[];
  notes: string[];
  check_command: string;
}
export interface ReportProblem { field: string; message: string }
export interface ReportsInfo { reports: ReportSpec[]; problems: ReportProblem[][]; has_project: boolean; dirty: boolean }
export type RunStatusName = "succeeded" | "warning" | "failed" | "partial" | "skipped" | "missed";
export interface RunStep { kind: string; target: string; status: "ok" | "warning" | "failed"; rows?: number | null; ms: number; message?: string | null }
export interface RunOutput { path: string; target: string; bytes?: number | null; written: boolean; error?: string | null }
export interface RunRecord {
  run_id: string; report_id: string; report_name: string; trigger: string; dry_run: boolean;
  started_at: string; status: RunStatusName; exit_code: number;
  steps: RunStep[]; outputs: RunOutput[]; project_saved: boolean; error?: string | null; problems: ReportProblem[];
}

export interface SavedConnector {
  id: string; name: string; path: string; table_name: string; locale: string;
  schema: [string, string][];
  fingerprint: string;
  /** xlsx, xls, ods: the worksheet (null: the first) and whether row 1 holds column names. */
  sheet?: string | null;
  header?: boolean;
  source_type?: "local_file" | "local_folder" | "rest_api" | "postgres" | "mysql" | "sqlserver";
  query?: string | null;
  credential_ref?: string | null;
  /** Refresh every this many minutes while the project is open (null: only when asked). */
  refresh_minutes?: number | null;
  /** Database connections: refresh only the rows past the largest value of this column. */
  incremental_key?: string | null;
  /** Folder connections (path is the folder): file name pattern and CSV encoding (null: detected). */
  pattern?: string | null;
  encoding?: string | null;
  /** Folder connections: also read the files of subfolders. */
  recursive?: boolean;
}
export interface ConnectorStatus { id: string; available: boolean; changed: boolean }
export interface TransformPreview { columns: string[]; rows: Scalar[][]; truncated: boolean }
export interface ColumnProfile {
  name: string;
  sql_type: string;
  null_count: number;
  empty_count: number;
  distinct_count: number;
  min: Scalar | null;
  max: Scalar | null;
}
export interface TableProfile {
  table: string;
  row_count: number;
  columns: ColumnProfile[];
}
export interface TransformJobSnapshot {
  id: string;
  pipeline_id: string;
  output_table: string;
  incremental: boolean;
  pipeline: TransformPipeline | null;
  started_at_ms: number;
  finished_at_ms: number | null;
  result_rows: number | null;
  status: "queued" | "running" | "cancelling" | "completed" | "cancelled" | "failed";
  phase: string;
  result: TableInfo | null;
  error: string | null;
}


export interface Page {
  columns: string[];
  row_ids: number[];
  rows: Scalar[][];
  total: number;
}
export interface SortCursor {
  value: string | null;
  rid: number;
  query_id: string;
}
export interface KeysetPage {
  page: Page;
  next_cursor: SortCursor | null;
}

export interface Sort {
  column: string;
  descending: boolean;
  /** 사용자 지정 목록 order for a text column. */
  list?: string[];
}

export interface ColumnFilter {
  column: string;
  criterion: string;
}

export interface SheetTab {
  name: string;
  hidden: boolean;
  /** #RRGGBB */
  color: string | null;
}

export interface BookInfo {
  needs_project: boolean;
  /** What XLSX would not keep (`Data`, `Dashboard`, …); see `projectFeatureLabel`. */
  project_only: string[];
  /** What the opened file has that saving it will lose; see `lostLabel`. */
  lost?: string[];
  sheets: string[];
  tables: TableInfo[];
  path: string | null;
  dirty: boolean;
  tabs: SheetTab[];
  can_undo: boolean;
  can_redo: boolean;
  font: [string, number];
  protected: boolean[];
  book_protected: boolean;
  /** 1904 날짜 체계 */
  date1904: boolean;
  /** 반복 계산 */
  iterate: boolean;
  /** 반복 계산의 최대 반복 횟수 */
  iterate_count: number;
  /** 반복 계산의 최대 변화 */
  iterate_delta: number;
  book_password: boolean;
  /** 암호 설정: saved files are encrypted. */
  encrypted?: boolean;
  /** Power Query queries in the opened xlsx. */
  power_queries?: number;
}

export interface Range {
  r0: number;
  c0: number;
  r1: number;
  c1: number;
}

export type Direction = "Up" | "Down" | "Left" | "Right";

export const isTauri = () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

// 검토 → 통합 문서 비교·수식 감사 (docs/design/workbook-compare.md, compare_commands.rs)
export type DiffKind = "added" | "removed" | "value_changed" | "formula_changed" | "formula_to_constant" | "constant_to_formula" | "format_changed";
export interface CompareCellSide { row: number; col: number; input: string; value: string }
export interface CellDiff { kind: DiffKind; col: number; cell: string; old?: CompareCellSide; new?: CompareCellSide; format?: string[]; impact?: number }
export interface DiffCounts {
  added: number; removed: number; values: number; formulas: number; formula_to_constant: number;
  constant_to_formula: number; formats: number; inserted_rows: number; deleted_rows: number;
  inserted_cols: number; deleted_cols: number; rules: number;
}
export interface SheetDiff {
  name: string; status: "same" | "changed" | "added" | "removed"; old_index?: number; new_index?: number;
  inserted_rows: number[]; deleted_rows: number[]; inserted_cols: number[]; deleted_cols: number[]; aligned: boolean;
  row_runs: [number, number, number][]; col_runs: [number, number, number][];
  counts: DiffCounts; cells: CellDiff[];
}
export type RuleKind = "name" | "validation" | "conditional_format";
export interface RuleDiff { kind: RuleKind; change: "added" | "removed" | "changed"; sheet?: string; old?: { range: string; rule: string }; new?: { range: string; rule: string } }
export interface CompareReport { sheets: SheetDiff[]; rules: RuleDiff[]; counts: DiffCounts; truncated: boolean }
export interface WindowCell { input: string; text: string }
export type FindingKind = "ref_error" | "missing_sheet" | "error_value" | "external_link" | "blank_reference" | "constant_in_formula_run" | "inconsistent_formula";
export interface AuditFinding { kind: FindingKind; sheet: number; sheet_name: string; row: number; col: number; cell: string; input: string; detail: string }
export interface AuditReport { formula_cells: number; distinct_formulas: number; counts: Partial<Record<FindingKind, number>>; findings: AuditFinding[]; truncated: boolean }

export interface InspectFinding { kind: string; place: string; detail: string; xlsx: boolean }
export interface InspectCategory {
  id: string;
  count: number;
  xlsx_count: number;
  items: InspectFinding[];
  undoable: boolean;
  warnings: { code: string; count: number }[];
}

const commands = {
  inspectDocument: () => invoke<InspectCategory[]>("inspect_document"),
  removeInspected: (category: string) => invoke<BookInfo>("remove_inspected", { category }),
  bookInfo: () => invoke<BookInfo>("book_info"),
  newBook: () => invoke<BookInfo>("new_book"),
  openFile: (path: string, password: string | null = null) => invoke<BookInfo>("open_file", { path, password }),
  setFilePassword: (password: string | null) => invoke<BookInfo>("set_file_password", { password }),
  takeLockedFile: () => invoke<string | null>("take_locked_file"),
  /** Writes one sheet as shown (Excel "CSV UTF-8"); `encoding` null = UTF-8 with BOM. */
  exportSheetCsv: (sheet: number, path: string, encoding: string | null = null) =>
    invoke<void>("export_sheet_csv", { sheet, path, encoding }),
  saveFile: (path: string, exportOnly = false) => invoke<BookInfo>("save_file", { path, exportOnly }),
  /** xlsx with every data sheet added as tabs (values only, split at 1,048,575 rows). */
  saveXlsxWithDataSheets: (path: string) => invoke<BookInfo>("save_xlsx_with_data_sheets", { path }),
  functionNames: () => invoke<string[]>("function_names"),

  addSheet: () => invoke<BookInfo>("add_sheet"),
  renameSheet: (sheet: number, name: string) => invoke<BookInfo>("rename_sheet", { sheet, name }),
  deleteSheet: (sheet: number) => invoke<BookInfo>("delete_sheet", { sheet }),

  layout: (sheet: number) => invoke<SheetLayout>("layout", { sheet }),
  viewport: (sheet: number, row0: number, col0: number, row1: number, col1: number, formulas = false) =>
    invoke<Viewport>("viewport", { sheet, row0, col0, row1, col1, formulas }),
  tracePrecedents: (sheet: number, row: number, col: number) => invoke<TraceArea[]>("trace_precedents", { sheet, row, col }),
  traceDependents: (sheet: number, row: number, col: number) => invoke<TraceArea[]>("trace_dependents", { sheet, row, col }),
  shapes: (sheet: number) => invoke<Shape[]>("shapes", { sheet }),
  addShape: (sheet: number, row: number, col: number, kind: ShapeKind) => invoke<Shape>("add_shape", { sheet, row, col, kind }),
  updateShape: (shape: Shape) => invoke<void>("update_shape", { shape }),
  deleteShape: (id: number) => invoke<void>("delete_shape", { id }),
  sparklines: (sheet: number) => invoke<SparklineView[]>("sparklines", { sheet }),
  sparklineGroups: (sheet: number) => invoke<SparklineGroup[]>("sparkline_groups", { sheet }),
  addSparklines: (sheet: number, kind: SparkKind, data: string, location: Range) =>
    invoke<SparklineGroup>("add_sparklines", { sheet, kind, data, location }),
  updateSparklineGroup: (group: SparklineGroup) => invoke<void>("update_sparkline_group", { group }),
  deleteSparklines: (sheet: number, range: Range) => invoke<void>("delete_sparklines", { sheet, range }),
  slicers: (sheet: number) => invoke<SlicerView[]>("slicers", { sheet }),
  addSlicer: (table: string, column: string, sheet: number) => invoke<Slicer>("add_slicer", { table, column, sheet }),
  addPivotSlicer: (pivot: number, field: string, sheet: number) => invoke<Slicer>("add_pivot_slicer", { pivot, field, sheet }),
  updateSlicer: (slicer: Slicer) => invoke<void>("update_slicer", { slicer }),
  deleteSlicer: (id: number) => invoke<void>("delete_slicer", { id }),
  slicerSelect: (id: number, values: string[] | null) => invoke<RecalcStats>("slicer_select", { id, values }),
  pivotDateFields: (pivot: number) => invoke<string[]>("pivot_date_fields", { pivot }),
  addTimeline: (pivot: number, field: string, sheet: number) => invoke<Slicer>("add_timeline", { pivot, field, sheet }),
  timelineSelect: (id: number, period: [string, string] | null) => invoke<RecalcStats>("timeline_select", { id, period }),
  addDataTable: (sheet: number, range: Range, rowInput: string | null, colInput: string | null) =>
    invoke<RecalcStats>("add_data_table", { sheet, range, rowInput, colInput }),
  deleteDataTable: (sheet: number, row: number, col: number) => invoke<RecalcStats>("delete_data_table", { sheet, row, col }),
  dataTableAt: (sheet: number, row: number, col: number) => invoke<boolean>("data_table_at", { sheet, row, col }),
  watches: () => invoke<WatchView[]>("watches"),
  addWatches: (sheet: number, range: Range) => invoke<number>("add_watches", { sheet, range }),
  deleteWatches: (watches: Watch[]) => invoke<void>("delete_watches", { watches }),
  forecastInfo: (sheet: number, timeline: string, values: string) => invoke<ForecastInfo>("forecast_info", { sheet, timeline, values }),
  forecastSheet: (sheet: number, options: ForecastOptions) => invoke<number>("forecast_sheet", { sheet, options }),
  scenarios: (sheet: number) => invoke<Scenario[]>("scenarios", { sheet }),
  setScenario: (scenario: Scenario) => invoke<void>("set_scenario", { scenario }),
  deleteScenario: (sheet: number, name: string) => invoke<void>("delete_scenario", { sheet, name }),
  showScenario: (sheet: number, name: string) => invoke<RecalcStats>("show_scenario", { sheet, name }),
  scenarioSummary: (sheet: number, results: [number, number][]) => invoke<number>("scenario_summary", { sheet, results }),
  protectBook: (password: string | null) => invoke<void>("protect_book", { password }),
  setDate1904: (on: boolean) => invoke<RecalcStats>("set_date1904", { on }),
  setIteration: (on: boolean, count?: number, delta?: number) =>
    invoke<RecalcStats>("set_iteration", { on, count: count ?? null, delta: delta ?? null }),
  unprotectBook: (password: string | null) => invoke<void>("unprotect_book", { password }),
  customViews: () => invoke<{ name: string; active_sheet: number; zoom?: number | null }[]>("custom_views"),
  addCustomView: (name: string, active: number, zoom: number) => invoke<unknown>("add_custom_view", { name, active, zoom }),
  deleteCustomView: (name: string) => invoke<void>("delete_custom_view", { name }),
  showCustomView: (name: string) => invoke<number>("show_custom_view", { name }),
  checkErrors: (sheet: number, range: Range, rules: ErrorRule[]) => invoke<CellError[]>("check_errors", { sheet, range, rules }),
  scanErrors: (sheet: number, fromRow: number, rules: ErrorRule[]) =>
    invoke<{ errors: CellError[]; next_row: number | null }>("scan_errors", { sheet, fromRow, rules }),
  fixErrors: (sheet: number, range: Range, rule: ErrorRule, century: number) =>
    invoke<void>("fix_errors", { sheet, range, rule, century }),
  ignoreErrors: (sheet: number, range: Range, rules: ErrorRule[]) => invoke<void>("ignore_errors", { sheet, range, rules }),
  resetIgnoredErrors: (sheet: number) => invoke<void>("reset_ignored_errors", { sheet }),
  formulaSteps: (sheet: number, row: number, col: number) => invoke<EvalStep[]>("formula_steps", { sheet, row, col }),
  formulaDependencyGraph: () => invoke<FormulaDependencyGraph>("formula_dependency_graph"),
  cellDetail: (sheet: number, row: number, col: number) => invoke<CellDetail>("cell_detail", { sheet, row, col }),
  selectionStats: (sheet: number, ranges: Range[]) => invoke<SelectionStats>("selection_stats_of", { sheet, ranges }),
  navigateEdge: (sheet: number, row: number, col: number, dir: Direction) =>
    invoke<[number, number]>("navigate_edge", { sheet, row, col, dir }),
  currentRegion: (sheet: number, row: number, col: number) => invoke<Range>("current_region", { sheet, row, col }),
  autosumFormula: (sheet: number, row: number, col: number) => invoke<string>("autosum_formula", { sheet, row, col }),
  find: (sheet: number, query: string, row: number, col: number, matchCase: boolean) =>
    invoke<[number, number] | null>("find", { sheet, query, row, col, matchCase }),
  findAll: (sheet: number | null, query: string, matchCase: boolean, wholeCell: boolean, offset: number, limit: number) =>
    invoke<FindAllPage>("find_all", { sheet, query, matchCase, wholeCell, offset, limit }),

  setCell: (sheet: number, row: number, col: number, input: string) =>
    invoke<RecalcStats>("set_cell", { sheet, row, col, input }),
  columnEntries: (sheet: number, row: number, col: number) => invoke<string[]>("column_entries", { sheet, row, col }),
  autocorrectCell: (sheet: number, row: number, col: number, before: string, options: import("./autocorrect").AutoCorrectOptions) =>
    invoke<RecalcStats | null>("autocorrect_cell", { sheet, row, col, before, options }),
  setRichText: (sheet: number, row: number, col: number, runs: TextRun[]) => invoke<RecalcStats>("set_rich_text", { sheet, row, col, runs }),
  calculatedColumnOffer: (sheet: number, row: number, col: number) =>
    invoke<Range | null>("calculated_column_offer", { sheet, row, col }),
  overwriteCalculatedColumn: (sheet: number, row: number, col: number) =>
    invoke<RecalcStats>("overwrite_calculated_column", { sheet, row, col }),
  setCells: (sheet: number, cells: [number, number, string][]) => invoke<RecalcStats>("set_cells", { sheet, cells }),
  /** Ctrl+Enter: `input` was typed at (row, col); relative references move from there. */
  fillRanges: (sheet: number, ranges: Range[], row: number, col: number, input: string) =>
    invoke<RecalcStats>("fill_ranges", { sheet, ranges, row, col, input }),
  clearRanges: (sheet: number, ranges: Range[], what: "contents" | "formats" | "all") =>
    invoke<RecalcStats>("clear_ranges", { sheet, ranges, what }),
  cellStyleGallery: (sheet: number, row: number, col: number) => invoke<CellStyleGallery>("cell_style_gallery", { sheet, row, col }),
  applyCellStyle: (sheet: number, ranges: Range[], name: string) => invoke<RecalcStats>("apply_cell_style", { sheet, ranges, name }),
  createCellStyle: (sheet: number, row: number, col: number, name: string) => invoke<RecalcStats>("create_cell_style", { sheet, row, col, name }),
  updateCellStyle: (sheet: number, row: number, col: number, name: string) => invoke<RecalcStats>("update_cell_style", { sheet, row, col, name }),
  renameCellStyle: (name: string, newName: string) => invoke<RecalcStats>("rename_cell_style", { name, newName }),
  deleteCellStyle: (name: string) => invoke<RecalcStats>("delete_cell_style", { name }),
  insertCheckboxes: (sheet: number, ranges: Range[]) => invoke<RecalcStats>("insert_checkboxes", { sheet, ranges }),
  /** Sets all checkboxes of the ranges to the same value. */
  toggleCheckboxes: (sheet: number, ranges: Range[]) => invoke<RecalcStats>("toggle_checkboxes", { sheet, ranges }),
  /** Every format change of all ranges as one undo step. */
  formatRanges: (sheet: number, ranges: Range[], change: FormatChange) => invoke<RecalcStats>("format_ranges", { sheet, ranges, change }),
  editLines: (sheet: number, rows: boolean, ranges: Range[], change: LineEdit) =>
    invoke<RecalcStats>("edit_lines", { sheet, rows, ranges, change }),
  /** 셀 삽입·삭제: the other cells of the rows or columns move. */
  moveCells: (sheet: number, ranges: Range[], insert: boolean, how: ShiftHow) => invoke<RecalcStats>("move_cells", { sheet, ranges, insert, how }),
  /** 복사한 셀 삽입, 잘라낸 셀 삽입 at a cell. */
  insertCopied: (sheet: number, row: number, col: number, right: boolean) => invoke<RecalcStats>("insert_copied", { sheet, row, col, right }),
  /** Rows (or columns) of the table around `range`. */
  editTableLines: (sheet: number, range: Range, rows: boolean, change: TableEdit) =>
    invoke<RecalcStats>("edit_table_lines", { sheet, range, rows, change }),
  goToSpecial: (sheet: number, ranges: Range[], row: number, col: number, kind: GoToKind) =>
    invoke<GoToResult>("go_to_special", { sheet, ranges, row, col, kind }),
  copyRanges: (sheet: number, ranges: Range[], cut: boolean) => invoke<string>("copy_ranges", { sheet, ranges, cut }),
  copy: (sheet: number, range: Range, cut: boolean) => invoke<string>("copy", { sheet, range, cut }),
  clearClipboard: () => invoke<void>("clear_clipboard"),
  paste: (sheet: number, row: number, col: number, text: string, internal: boolean) =>
    invoke<RecalcStats>("paste", { sheet, row, col, text, internal }),
  copyFill: (sheet: number, source: Range, target: Range) => invoke<RecalcStats>("copy_fill", { sheet, source, target }),
  autoFill: (sheet: number, source: Range, target: Range) => invoke<RecalcStats>("auto_fill", { sheet, source, target }),
  seriesDefaults: (sheet: number, range: Range) => invoke<SeriesDefaults>("series_defaults", { sheet, range }),
  fillSeries: (sheet: number, range: Range, options: SeriesOptions) => invoke<{ filled: number; stats: RecalcStats }>("fill_series", { sheet, range, options }),
  analyze: (sheet: number, options: AnalysisOptions) => invoke<AnalysisResult>("analyze", { sheet, options }),
  consolidate: (sheet: number, row: number, col: number, options: ConsolidateOptions) => invoke<ConsolidateResult>("consolidate", { sheet, row, col, options }),
  undo: () => invoke<RecalcStats>("undo"),
  memos: (sheet: number) => invoke<Memo[]>("memos", { sheet }),
  setMemo: (sheet: number, row: number, col: number, text: string | null) =>
    invoke<RecalcStats>("set_memo", { sheet, row, col, text }),
  clearMemos: (sheet: number, range: Range) => invoke<RecalcStats>("clear_memos", { sheet, range }),
  commentThreads: (sheet: number | null) => invoke<CommentThread[]>("comment_threads", { sheet }),
  addComment: (sheet: number, row: number, col: number, author: string, text: string) =>
    invoke<RecalcStats>("add_comment", { sheet, row, col, author, text }),
  editComment: (id: string, author: string, text: string) => invoke<RecalcStats>("edit_comment", { id, author, text }),
  deleteComment: (id: string, author: string) => invoke<RecalcStats>("delete_comment", { id, author }),
  resolveComment: (id: string, resolved: boolean) => invoke<RecalcStats>("resolve_comment", { id, resolved }),
  moveSheet: (from: number, to: number) => invoke<BookInfo>("move_sheet", { from, to }),
  copySheet: (sheet: number, to: number) => invoke<BookInfo>("copy_sheet", { sheet, to }),
  setSheetColor: (sheet: number, color: string | null) => invoke<BookInfo>("set_sheet_color", { sheet, color }),
  setSheetHidden: (sheet: number, hidden: boolean) => invoke<BookInfo>("set_sheet_hidden", { sheet, hidden }),
  autosave: () => invoke<boolean>("autosave"),
  recoveryList: () => invoke<RecoveredFile[]>("recovery_list"),
  recoveryOpen: (id: string, password: string | null = null) => invoke<BookInfo>("recovery_open", { id, password }),
  recoveryDiscard: (id: string) => invoke<void>("recovery_discard", { id }),
  pictures: (sheet: number) => invoke<Picture[]>("pictures", { sheet }),
  addRangePicture: (sheet: number, row: number, col: number, data: string, width: number, height: number, source: [number, { r0: number; c0: number; r1: number; c1: number }] | null) =>
    invoke<Picture>("add_range_picture", { sheet, row, col, data, width, height, source }),
  linkedPictures: () => invoke<Picture[]>("linked_pictures"),
  setPictureSnapshot: (id: number, data: string) => invoke<void>("set_picture_snapshot", { id, data }),
  pictureData: (id: number) => invoke<string>("picture_data", { id }),
  addPictureFile: (sheet: number, row: number, col: number, path: string) => invoke<Picture>("add_picture_file", { sheet, row, col, path }),
  addPictureData: (sheet: number, row: number, col: number, data: string) => invoke<Picture>("add_picture_data", { sheet, row, col, data }),
  updatePicture: (p: Picture) => invoke<void>("update_picture", { id: p.id, name: p.name, anchor: p.anchor }),
  deletePicture: (id: number) => invoke<void>("delete_picture", { id }),
  charts: (sheet: number) => invoke<Chart[]>("charts", { sheet }),
  addChart: (sheet: number, kind: ChartKind, range: Range) => invoke<Chart>("add_chart", { sheet, kind, range }),
  updateChart: (chart: Chart) => invoke<void>("update_chart", { chart }),
  deleteChart: (id: number) => invoke<void>("delete_chart", { id }),
  chartData: (id: number) => invoke<ChartData>("chart_data", { id }),
  conditionalFormats: (sheet: number) => invoke<CfView[]>("conditional_formats", { sheet }),
  addConditionalFormat: (sheet: number, ranges: Range[], rule: CfRule) =>
    invoke<RecalcStats>("add_conditional_format_to", { sheet, ranges, rule }),
  deleteConditionalFormat: (sheet: number, index: number) => invoke<RecalcStats>("delete_conditional_format", { sheet, index }),
  clearConditionalFormats: (sheet: number, range: Range | null) =>
    invoke<RecalcStats>("clear_conditional_formats", { sheet, range }),
  filesExist: (paths: string[]) => invoke<boolean[]>("files_exist", { paths }),
  pasteTable: (sheet: number, row: number, col: number, table: PasteTable) =>
    invoke<RecalcStats>("paste_table", { sheet, row, col, table }),
  pasteSpecial: (sheet: number, row: number, col: number, options: PasteSpecial) =>
    invoke<RecalcStats>("paste_special", { sheet, row, col, options }),
  paintFormat: (sourceSheet: number, source: Range, sheet: number, target: Range) =>
    invoke<[Range, RecalcStats]>("paint_format", { sourceSheet, source, sheet, target }),
  pivotFields: (source: PivotSource, sheet: number) => invoke<string[]>("pivot_fields", { source, sheet }),
  pivotFieldValues: (def: PivotDef, field: string) => invoke<string[]>("pivot_field_values", { def, field }),
  listPivots: () => invoke<PivotDef[]>("list_pivots"),
  dashboards: () => invoke<Dashboard[]>("dashboards"),
  saveDashboard: (dashboard: Dashboard) => invoke<Dashboard>("save_dashboard", { dashboard }),
  deleteDashboard: (id: number) => invoke<void>("delete_dashboard", { id }),
  moveDashboard: (id: number, to: number) => invoke<void>("move_dashboard", { id, to }),
  dashboardView: (id: number) => invoke<DashboardItemView[]>("dashboard_view", { id }),
  dashboardFilterColumns: (id: number) => invoke<Record<string, ColumnKind>>("dashboard_filter_columns", { id }),
  dashboardFilterValues: (id: number, field: string, search: string) => invoke<string[]>("dashboard_filter_values", { id, field, search }),
  qualityRules: (table: string) => invoke<QualityRule[]>("quality_rules", { table }),
  setQualityRules: (table: string, rules: QualityRule[]) => invoke<void>("set_quality_rules", { table, rules }),
  pivotAt: (sheet: number, row: number, col: number) => invoke<PivotDef | null>("pivot_at", { sheet, row, col }),
  savePivot: (def: PivotDef, newSheet: boolean) => invoke<PivotDef>("save_pivot", { def, newSheet }),
  checkPivotCalculated: (def: PivotDef) => invoke<PivotCalcField[]>("check_pivot_calculated", { def }),
  refreshPivots: () => invoke<RecalcStats>("refresh_pivots"),
  pivotCell: (sheet: number, row: number, col: number) => invoke<PivotCell | null>("pivot_cell", { sheet, row, col }),
  pivotToggles: (sheet: number) => invoke<PivotToggle[]>("pivot_toggles", { sheet }),
  setPivotCollapsed: (id: number, change: PivotCollapseChange) => invoke<RecalcStats>("set_pivot_collapsed", { id, change }),
  drillPivot: (sheet: number, row: number, col: number, asTable: boolean) => invoke<PivotDrill>("drill_pivot", { sheet, row, col, asTable }),
  deletePivot: (id: number) => invoke<RecalcStats>("delete_pivot", { id }),
  sortRange: (sheet: number, range: Range, keys: SortKey[], hasHeader: boolean) =>
    invoke<RecalcStats>("sort_range", { sheet, range, keys, hasHeader }),
  toggleAutoFilter: (sheet: number, range: Range) => invoke<AutoFilter | null>("toggle_auto_filter", { sheet, range }),
  autoFilter: (sheet: number) => invoke<AutoFilter | null>("auto_filter", { sheet }),
  setFilterColumn: (sheet: number, filter: SheetColumnFilter) => invoke<RecalcStats>("set_filter_column", { sheet, filter }),
  clearFilters: (sheet: number) => invoke<RecalcStats>("clear_filters", { sheet }),
  applyFilter: (sheet: number) => invoke<RecalcStats>("apply_filter", { sheet }),
  filterValues: (sheet: number, col: number) => invoke<FilterValue[]>("filter_values", { sheet, col }),
  filterColors: (sheet: number, col: number) => invoke<ColumnColors>("filter_colors", { sheet, col }),
  rangeColors: (sheet: number, range: Range, col: number, hasHeader: boolean) =>
    invoke<ColumnColors>("range_colors", { sheet, range, col, hasHeader }),
  textToColumns: (sheet: number, range: Range, options: SplitOptions) => invoke<RecalcStats>("text_to_columns", { sheet, range, options }),
  removeDuplicates: (sheet: number, range: Range, cols: number[], hasHeader: boolean) =>
    invoke<{ removed: number; remaining: number }>("remove_duplicates", { sheet, range, cols, hasHeader }),
  validationAt: (sheet: number, row: number, col: number) => invoke<Validation | null>("validation_at", { sheet, row, col }),
  /** One rule over all the ranges; null takes the rules there away. */
  setValidation: (sheet: number, ranges: Range[], rule: Validation | null) => invoke<RecalcStats>("set_validation_of", { sheet, ranges, rule }),
  previewFormula: (sheet: number, row: number, col: number, expression: string) =>
    invoke<FormulaPreview>("preview_formula", { sheet, row, col, expression }),
  formulaProblem: (sheet: number, row: number, col: number, input: string) =>
    invoke<FormulaProblem | null>("formula_problem", { sheet, row, col, input }),
  validateInput: (sheet: number, row: number, col: number, input: string) =>
    invoke<ValidationFailure | null>("validate_input", { sheet, row, col, input }),
  listItems: (sheet: number, row: number, col: number) => invoke<string[] | null>("list_items", { sheet, row, col }),
  flashFill: (sheet: number, row: number, col: number) => invoke<[number, RecalcStats]>("flash_fill", { sheet, row, col }),
  replaceAll: (sheet: number | null, find: string, replace: string, matchCase: boolean, wholeCell: boolean) =>
    invoke<[number, RecalcStats]>("replace_all", { sheet, find, replace, matchCase, wholeCell }),
  replaceInCell: (sheet: number, row: number, col: number, find: string, replace: string, matchCase: boolean, wholeCell: boolean) =>
    invoke<boolean>("replace_in_cell", { sheet, row, col, find, replace, matchCase, wholeCell }),
  names: () => invoke<NameView[]>("names"),
  addName: (name: string, scope: number | null, formula: string) => invoke<void>("add_name", { name, scope, formula }),
  updateName: (name: string, scope: number | null, newName: string, newScope: number | null, formula: string) =>
    invoke<void>("update_name", { name, scope, newName, newScope, formula }),
  deleteName: (name: string, scope: number | null) => invoke<void>("delete_name", { name, scope }),
  linkAt: (sheet: number, row: number, col: number) => invoke<LinkView | null>("link_at", { sheet, row, col }),
  setLink: (sheet: number, row: number, col: number, target: string, internal: boolean, text: string | null) =>
    invoke<RecalcStats>("set_link", { sheet, row, col, target, internal, text }),
  deleteLink: (sheet: number, row: number, col: number) => invoke<RecalcStats>("delete_link", { sheet, row, col }),
  goalSeek: (sheet: number, setCell: [number, number], target: number, changing: [number, number]) =>
    invoke<GoalSeekResult>("goal_seek", { sheet, setCell, target, changing }),
  openLink: (url: string) => invoke<void>("open_link", { url }),
  printPage: () => invoke<void>("print_page"),
  savePng: (path: string, data: string) => invoke<void>("save_png", { path, data }),
  outline: (sheet: number) => invoke<OutlineView>("outline", { sheet }),
  group: (sheet: number, rows: boolean, from: number, to: number) => invoke<RecalcStats>("group", { sheet, rows, from, to }),
  ungroup: (sheet: number, rows: boolean, from: number, to: number) => invoke<RecalcStats>("ungroup", { sheet, rows, from, to }),
  clearOutline: (sheet: number) => invoke<RecalcStats>("clear_outline", { sheet }),
  toggleGroup: (sheet: number, rows: boolean, index: number, level: number, collapse: boolean) =>
    invoke<RecalcStats>("toggle_group", { sheet, rows, index, level, collapse }),
  showOutlineLevel: (sheet: number, rows: boolean, level: number) => invoke<RecalcStats>("show_outline_level", { sheet, rows, level }),
  subtotal: (sheet: number, range: Range, options: { group_col: number; func: SubtotalFn; value_cols: number[]; replace: boolean }) =>
    invoke<RecalcStats>("subtotal", { sheet, range, options }),
  removeSubtotals: (sheet: number, range: Range) => invoke<RecalcStats>("remove_subtotals", { sheet, range }),
  tablesOn: (sheet: number) => invoke<TableView[]>("tables_on", { sheet }),
  createTable: (sheet: number, range: Range, hasHeader: boolean, style: string) => invoke<TableView>("create_table", { sheet, range, hasHeader, style }),
  updateTable: (update: { name: string; new_name: string; style: string; stripes: boolean; totals: boolean }) =>
    invoke<RecalcStats>("update_table", { update }),
  convertTableToRange: (name: string) => invoke<RecalcStats>("convert_table_to_range", { name }),
  protection: (sheet: number) => invoke<ProtectionView>("protection", { sheet }),
  protectSheet: (sheet: number, password: string | null, options: ProtectOptions) => invoke<void>("protect_sheet", { sheet, password, options }),
  unprotectSheet: (sheet: number, password: string | null) => invoke<void>("unprotect_sheet", { sheet, password }),
  setLocked: (sheet: number, range: Range, locked: boolean) => invoke<RecalcStats>("set_locked", { sheet, range, locked }),
  pageSetup: (sheet: number) => invoke<PageSetup>("page_setup", { sheet }),
  setPageSetup: (setup: PageSetup) => invoke<void>("set_page_setup", { setup }),
  pageView: (sheet: number) => invoke<{ preview: boolean; zoom: number | null }>("page_view", { sheet }),
  setPageView: (sheet: number, view: { preview: boolean; zoom: number | null }) => invoke<void>("set_page_view", { sheet, view }),
  insertPageBreak: (sheet: number, row: number, col: number) => invoke<void>("insert_page_break", { sheet, row, col }),
  removePageBreak: (sheet: number, row: number, col: number) => invoke<void>("remove_page_break", { sheet, row, col }),
  resetPageBreaks: (sheet: number) => invoke<void>("reset_page_breaks", { sheet }),
  redo: () => invoke<RecalcStats>("redo"),

  insertRows: (sheet: number, at: number, count: number) => invoke<RecalcStats>("insert_rows", { sheet, at, count }),
  deleteRows: (sheet: number, at: number, count: number) => invoke<RecalcStats>("delete_rows", { sheet, at, count }),
  insertColumns: (sheet: number, at: number, count: number) =>
    invoke<RecalcStats>("insert_columns", { sheet, at, count }),
  deleteColumns: (sheet: number, at: number, count: number) =>
    invoke<RecalcStats>("delete_columns", { sheet, at, count }),
  setColumnWidth: (sheet: number, c0: number, c1: number, px: number) =>
    invoke<void>("set_column_width", { sheet, c0, c1, px }),
  setRowHeight: (sheet: number, r0: number, r1: number, px: number) =>
    invoke<void>("set_row_height", { sheet, r0, r1, px }),
  setHidden: (sheet: number, rows: boolean, from: number, to: number, hidden: boolean) =>
    invoke<void>("set_hidden", { sheet, rows, from, to, hidden }),
  setFrozen: (sheet: number, rows: number, cols: number) => invoke<void>("set_frozen", { sheet, rows, cols }),
  setShowGridLines: (sheet: number, show: boolean) => invoke<void>("set_show_grid_lines", { sheet, show }),

  setStyle: (sheet: number, range: Range, path: string, value: string) =>
    invoke<RecalcStats>("set_style", { sheet, range, path, value }),
  setBorder: (sheet: number, range: Range, kind: string, style: string, color: string) =>
    invoke<RecalcStats>("set_border", { sheet, range, kind, style, color }),
  merge: (sheet: number, range: Range, center: boolean) => invoke<RecalcStats>("merge", { sheet, range, center }),
  unmerge: (sheet: number, range: Range) => invoke<RecalcStats>("unmerge", { sheet, range }),

  importData: (path: string, name: string, locale: string, encoding: string | null = null) =>
    invoke<TableInfo>("import_data", { path, name, locale, encoding }),
  importSpreadsheet: (path: string, name: string, sheet: string | null, header: boolean) =>
    invoke<TableInfo>("import_spreadsheet", { path, name, sheet, header }),
  importCombined: (sources: CombineSource[], name: string, locale: string) =>
    invoke<TableInfo>("import_combined", { sources, name, locale }),
  spreadsheetSheets: (path: string) => invoke<string[]>("spreadsheet_sheets", { path }),
  previewDataFile: (path: string, locale: string, encoding: string | null) =>
    invoke<FilePreview>("preview_data_file", { path, locale, encoding }),
  sqlPreview: (sql: string) => invoke<SqlPreview>("sql_preview", { sql }),
  sqlExplain: (sql: string, analyze: boolean) => invoke<SqlPlan>("sql_explain", { sql, analyze }),
  /** The query plan of a data cleaning pipeline (the SQL step editor). */
  sqlExplainStep: (pipeline: TransformPipeline, analyze: boolean) => invoke<SqlPlan>("sql_explain_step", { pipeline, analyze }),
  /** A one-step SQL pipeline for the editor's "save as recipe" (not saved yet). */
  sqlRecipe: (sql: string) => invoke<TransformPipeline>("sql_recipe", { sql }),
  sqlToTable: (sql: string, name: string, replace: boolean) => invoke<SqlRun>("sql_to_table", { sql, name, replace }),
  sqlFunctions: () => invoke<string[]>("sql_functions"),
  aiModels: (endpoint: string) => invoke<string[]>("ai_models", { endpoint }),
  aiAsk: (endpoint: string, model: string, table: string, question: string, mode: "explain" | "sql") =>
    invoke<AiAnswer>("ai_ask", { endpoint, model, table, question, mode }),
  profileDataTable: (table: string) => invoke<TableProfile>("profile_data_table", { table }),
  checkDataQuality: (table: string, rules: QualityRule[]) => invoke<QualityReport>("check_data_quality", { table, rules }),
  saveQualityFailures: (table: string, rules: QualityRule[], output: string) =>
    invoke<TableInfo>("save_quality_failures", { table, rules, output }),
  powerQueries: () => invoke<PqQueryView[]>("power_queries"),
  applyPowerQueries: (selected: string[], filePaths: Record<string, string>, databases: Record<string, PqDbLogin>) =>
    invoke<PqAppliedView[]>("apply_power_queries", { selected, filePaths, databases }),
  transformPipelines: () => invoke<SavedPipeline[]>("transform_pipelines"),
  saveTransformPipeline: (saved: SavedPipeline) => invoke<SavedPipeline[]>("save_transform_pipeline", { saved }),
  deleteTransformPipeline: (id: string) => invoke<SavedPipeline[]>("delete_transform_pipeline", { id }),
  previewTransform: (pipeline: TransformPipeline) => invoke<TransformPreview>("preview_transform", { pipeline }),
  executeTransformPipeline: (id: string, outputTable: string) =>
    invoke<TableInfo>("execute_transform_pipeline", { id, outputTable }),
  startTransformJob: (
    pipelineId: string,
    outputTable: string,
    incremental = false,
    pipelineOverride: TransformPipeline | null = null,
  ) => invoke<TransformJobSnapshot>("start_transform_job", { pipelineId, outputTable, incremental, pipelineOverride }),
  getTransformJob: (id: string) => invoke<TransformJobSnapshot>("get_transform_job", { id }),
  listTransformJobs: () => invoke<TransformJobSnapshot[]>("list_transform_jobs"),
  cancelTransformJob: (id: string) => invoke<TransformJobSnapshot>("cancel_transform_job", { id }),
  dataConnectors: () => invoke<SavedConnector[]>("data_connectors"),
  listReports: () => invoke<ReportsInfo>("list_reports"),
  saveReports: (reports: ReportSpec[]) => invoke<ReportsInfo>("save_reports", { reports }),
  previewReportPath: (template: string, report: string) => invoke<string>("preview_report_path", { template, report }),
  reportHistory: (reportId: string, limit?: number) => invoke<RunRecord[]>("report_history", { reportId, limit }),
  runReport: (reportId: string, dryRun: boolean) => invoke<RunRecord>("run_report", { reportId, dryRun }),
  cancelReportRun: () => invoke<void>("cancel_report_run"),
  reportOsTask: (reportId: string) => invoke<OsTaskInfo>("report_os_task", { reportId }),
  saveReportOsTask: (reportId: string, dir: string) => invoke<string[]>("save_report_os_task", { reportId, dir }),
  checkReportOsTask: (reportId: string) => invoke<RunRecord>("check_report_os_task", { reportId }),
  reportSchedules: () => invoke<ScheduleStatus[]>("report_schedules"),
  enableReportSchedule: (reportId: string) => invoke<ScheduleStatus[]>("enable_report_schedule", { reportId }),
  disableReportSchedule: (reportId: string) => invoke<ScheduleStatus[]>("disable_report_schedule", { reportId }),
  setWebhookAddress: (credentialRef: string, address: string) => invoke<void>("set_webhook_address", { credentialRef, address }),
  hasWebhookAddress: (credentialRef: string) => invoke<boolean>("has_webhook_address", { credentialRef }),
  deleteWebhookAddress: (credentialRef: string) => invoke<void>("delete_webhook_address", { credentialRef }),
  sendWebhookTest: (webhook: ReportWebhook, reportName: string) => invoke<void>("send_webhook_test", { webhook, reportName }),
  saveDbConnector: (connector: SavedConnector, password: string | null) =>
    invoke<TableInfo>("save_db_connector", { connector, password }),
  saveApiConnector: (connector: SavedConnector, token: string | null) =>
    invoke<TableInfo>("save_api_connector", { connector, token }),
  cancelConnectorFetch: (id: string) => invoke<boolean>("cancel_connector_fetch", { id }),
  setConnectorRefresh: (id: string, minutes: number | null) =>
    invoke<SavedConnector[]>("set_connector_refresh", { id, minutes }),
  dataConnectorStatuses: (ids?: string[]) => invoke<ConnectorStatus[]>("data_connector_statuses", { ids }),
  saveDataConnector: (connector: SavedConnector) => invoke<TableInfo>("save_data_connector", { connector }),
  refreshDataConnector: (id: string, acceptSchemaChange = false) =>
    invoke<TableInfo>("refresh_data_connector", { id, acceptSchemaChange }),
  deleteDataConnector: (id: string) => invoke<SavedConnector[]>("delete_data_connector", { id }),
  dataPage: (table: string, offset: number, limit: number, sort: Sort | null, filters: ColumnFilter[]) =>
    invoke<Page>("data_page", { table, offset, limit, sort, filters }),
  /** Large-table sequential scan; cursor is the last stable _rid from the previous page. */
  dataPageAfterRid: (table: string, afterRid: number | null, limit: number, filters: ColumnFilter[]) =>
    invoke<Page>("data_page_after_rid", { table, afterRid, limit, filters }),
  dataPageAfterSort: (table: string, cursor: SortCursor | null, limit: number, sort: Sort, filters: ColumnFilter[]) =>
    invoke<KeysetPage>("data_page_after_sort", { table, cursor, limit, sort, filters }),
  updateDataCell: (table: string, rid: number, column: string, text: string) =>
    invoke<RecalcStats>("update_data_cell", { table, rid, column, text }),
  /** Writes what the grid shows (its filters and sort) to CSV, Parquet or xlsx. */
  exportTable: (
    table: string,
    path: string,
    locale: string,
    encoding: string | null = null,
    sort: Sort | null = null,
    filters: ColumnFilter[] = [],
  ) => invoke<void>("export_table", { table, path, locale, encoding, sort, filters }),
  dropTable: (table: string) => invoke<BookInfo>("drop_table", { table }),
  compareWorkbooks: (oldPath: string, newPath: string | null, formats: boolean, alignRows: boolean) =>
    invoke<CompareReport>("compare_workbooks", { oldPath, newPath, formats, alignRows }),
  compareCells: (side: "old" | "new", sheet: number, rows: [number, number], cols: [number, number]) =>
    invoke<WindowCell[][]>("compare_cells", { side, sheet, rows, cols }),
  /** Saves the last comparison: the 차이 보고서 or a colored copy of the new side. */
  compareExport: (kind: "report" | "marked", path: string) => invoke<void>("compare_export", { kind, path }),
  compareClose: () => invoke<void>("compare_close"),
  auditFormulas: (blankReferences: boolean) => invoke<AuditReport>("audit_formulas", { blankReferences }),
  relationships: () => invoke<RelationshipStatus[]>("relationships"),
  suggestRelationships: () => invoke<RelationshipKeys[]>("suggest_relationships"),
  addRelationship: (k: RelationshipKeys) =>
    invoke<unknown>("add_relationship", {
      fromTable: k.from_table,
      fromColumn: k.from_column,
      toTable: k.to_table,
      toColumn: k.to_column,
    }),
  deleteRelationship: (id: number) => invoke<void>("delete_relationship", { id }),
  measures: () => invoke<Measure[]>("measures"),
  saveMeasure: (oldName: string | null, measure: Measure) => invoke<Measure>("save_measure", { oldName, measure }),
  deleteMeasure: (name: string) => invoke<void>("delete_measure", { name }),
  measurePreview: (expression: string, decimals: number | null) => invoke<string>("measure_preview", { expression, decimals }),
  dataJobProgress: () => invoke<DataJobStatus | null>("data_job_progress"),
  cancelDataJob: () => invoke<boolean>("cancel_data_job"),
  /** 채우기 → 시트 그룹: from `sheet` to the other grouped sheets. */
  fillAcross: (_sheet: number, _range: Range, _what: "all" | "contents" | "formats"): Promise<RecalcStats> =>
    Promise.reject(tr("먼저 시트 탭을 Ctrl+클릭해 시트를 두 개 이상 선택하세요.")),
};

/** The commands, with 시트 그룹 applied (see `sheetGroup.ts`). */
export const api = withSheetGroup(commands, (command, args) => invoke(command, args));

/** A long data-sheet command (import, export, query) while it runs. */
export interface DataJobStatus {
  /** `view`: a page of a sorted or filtered data sheet (saving its row order). */
  kind: "import" | "export" | "query" | "view" | "solve";
  label: string;
  elapsedMs: number;
  progress: {
    phase: "idle" | "converting" | "querying" | "finishing";
    /** 0..1 within the current phase, or null when it cannot be estimated. */
    fraction: number | null;
    bytesDone: number;
    bytesTotal: number;
    /** What bytesDone/bytesTotal count: bytes of text, or rows of a worksheet. */
    unit: "bytes" | "rows";
    rowsProcessed: number;
    cancelled: boolean;
  };
}

export function scalarText(s: Scalar): string {
  switch (s.t) {
    case "Empty":
      return "";
    case "Number":
      return String(s.v);
    case "Bool":
      return s.v ? "TRUE" : "FALSE";
    default:
      return s.v;
  }
}

/**
 * The core names the kind of an error in the screen's language, but the details after it are
 * Korean: each part between colons is translated when a translation is known. `{n}` in a
 * translation's key stands for a number.
 */
function translateDetail(text: string): string {
  if (getActiveLocale() === "ko-KR" || !/[가-힣]/.test(text)) return text;
  const part = (s: string) => {
    if (hasOwnTranslation(getActiveLocale(), s)) return tr(s);
    const numbers = s.match(/\d+(?:\.\d+)?/g) ?? [];
    const key = s.replace(/\d+(?:\.\d+)?/g, "{n}");
    if (!hasOwnTranslation(getActiveLocale(), key)) return s;
    let i = 0;
    return tr(key).replace(/\{n\}/g, () => numbers[i++]);
  };
  return text.split(": ").map(part).join(": ");
}

export function errorText(e: unknown): string {
  if (typeof e === "string") return translateDetail(e);
  if (e instanceof Error) return e.message;
  return JSON.stringify(e);
}

// ---------------------------------------------------------------- spelling

export type SpellScript = "latin" | "hangul" | "cyrillic" | "greek";
export interface SpellOptions {
  skip_uppercase: boolean;
  skip_with_digits: boolean;
}
export interface SpellInfo {
  dictionaries: { script: SpellScript; loaded: boolean; partial: boolean }[];
  user_words: number;
  folder: string;
}
export type SpellStep =
  | { kind: "word"; row: number; col: number; word: string; text: string; suggestions: string[] }
  | { kind: "working"; done: number; total: number }
  | { kind: "wrap" }
  | { kind: "done"; protected: number; unchecked: SpellScript[] };

export const spellApi = {
  start: (sheet: number, row: number, col: number, ranges: Range[] | null, options: SpellOptions) =>
    invoke<SpellInfo>("spell_start", { sheet, row, col, ranges, options }),
  next: () => invoke<SpellStep>("spell_next"),
  act: (act: "ignore" | "ignore_all" | "add" | "wrap") => invoke<void>("spell_act", { act }),
  change: (to: string, all: boolean) => invoke<[number, RecalcStats]>("spell_change", { to, all }),
  loadDictionary: (path: string) => invoke<SpellInfo>("spell_load_dictionary", { path }),
  removeDictionary: (script: SpellScript) => invoke<SpellInfo>("spell_remove_dictionary", { script }),
  license: () => invoke<string>("spell_license"),
};
