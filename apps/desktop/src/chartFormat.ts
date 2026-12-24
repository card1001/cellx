// 차트 서식: which settings a chart kind has, and changes to them. The core
// (`chartkeep::format`) joins them with the formatting of the file into
// `ChartData.look`, which is what is drawn and what the panel shows.
import type { AxisFormat, Chart, ChartFormat, ChartKind, GridFormat, SeriesFormat } from "./api";

export type AxisName = "category" | "value";

/** What the panel formats. */
export type FormatPart = { type: "series"; series: number; point?: number } | { type: "axis"; axis: AxisName } | { type: "legend" };

/** The element under a double click, from its `data-part`. */
export function parsePart(text: string | null | undefined): FormatPart | null {
  const [what, a, b] = (text ?? "").split(":");
  if (what === "series") return { type: "series", series: Number(a), point: b === undefined ? undefined : Number(b) };
  if ((what === "axis" || what === "grid") && (a === "category" || a === "value")) return { type: "axis", axis: a };
  return what === "legend" ? { type: "legend" } : null;
}

const stock = (kind: ChartKind) => kind.startsWith("Stock");
const LOG: ChartKind[] = ["Column", "Bar", "Line", "Area", "Scatter"];

export const isPie = (kind: ChartKind) => kind === "Pie" || kind === "Doughnut";
export const isLineKind = (kind: ChartKind) => kind === "Line" || kind === "Radar" || kind === "Scatter";
/** Both axes count. */
export const isXy = (kind: ChartKind) => kind === "Scatter" || kind === "Bubble";

/** Stock, waterfall, box, funnel and treemap charts have colors of their own. */
export const hasSeriesFormat = (kind: ChartKind) => !stock(kind) && !["Waterfall", "BoxPlot", "Funnel", "Treemap"].includes(kind);
/** The bins of a histogram are one series without points of their own. */
export const hasPointFormat = (kind: ChartKind) => hasSeriesFormat(kind) && kind !== "Histogram" && kind !== "Area";
export const hasGap = (chart: Chart) => chart.kind === "Column" || chart.kind === "Bar";
/** Stacked bars lie on each other. */
export const hasOverlap = (chart: Chart) => hasGap(chart) && (chart.grouping ?? "Clustered") === "Clustered";
export const hasAxisFormat = (kind: ChartKind, axis: AxisName) => !isPie(kind) && kind !== "Funnel" && kind !== "Treemap" && !(axis === "category" && kind === "Radar");
export const hasScale = (kind: ChartKind, axis: AxisName) => axis === "value" || isXy(kind);
export const hasLog = (kind: ChartKind, axis: AxisName) => hasScale(kind, axis) && LOG.includes(kind);
export const hasReverse = (kind: ChartKind) => LOG.includes(kind) || kind === "Histogram" || kind === "Waterfall";
export const hasMinorGrid = (kind: ChartKind, axis: AxisName) => axis === "value" || !(stock(kind) || kind === "BoxPlot");
export const hasMajorGrid = (kind: ChartKind, axis: AxisName) => axis === "value" || kind !== "BoxPlot";

/** The parts of a chart that can be formatted, `part` first choice. */
export function partFor(chart: Chart, part: FormatPart | null): FormatPart {
  const ok = (p: FormatPart) =>
    p.type === "series" ? hasSeriesFormat(chart.kind) : p.type === "axis" ? hasAxisFormat(chart.kind, p.axis) : chart.legend;
  if (part && ok(part)) return part.type === "series" && !hasPointFormat(chart.kind) ? { type: "series", series: part.series } : part;
  const first: FormatPart[] = [{ type: "series", series: 0 }, { type: "axis", axis: "value" }];
  return first.find(ok) ?? { type: "legend" };
}

export function withSeries(f: ChartFormat | null | undefined, series: number, point: number | undefined, change: SeriesFormat): ChartFormat {
  const s = f?.series?.[series] ?? {};
  const next = point === undefined ? { ...s, ...change } : { ...s, points: { ...s.points, [point]: { ...s.points?.[point], ...change } } };
  return { ...f, series: { ...f?.series, [series]: next } };
}

export function withAxis(f: ChartFormat | null | undefined, axis: AxisName, change: AxisFormat): ChartFormat {
  const key = axis === "value" ? "value_axis" : "category_axis";
  return { ...f, [key]: { ...f?.[key], ...change } };
}

export function withGrid(f: ChartFormat | null | undefined, axis: AxisName, which: "major_grid" | "minor_grid", change: GridFormat): ChartFormat {
  const now = f?.[axis === "value" ? "value_axis" : "category_axis"]?.[which];
  return withAxis(f, axis, { [which]: { ...now, ...change } });
}

const THEME_NAMES = ["bg1", "tx1", "bg2", "tx2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6"];
const OFFICE = ["#FFFFFF", "#000000", "#E7E6E6", "#44546A", "#4472C4", "#ED7D31", "#A5A5A5", "#FFC000", "#5B9BD5", "#70AD47"];

/** The theme colors and their lighter and darker ones, as names for the core
 *  and colors to show (approximately; the core works out the exact ones). */
export function themeSwatches(theme: string[] | undefined): { name: string; color: string }[][] {
  const base = theme?.length === THEME_NAMES.length ? theme : OFFICE;
  const shade = (hex: string, n: number) =>
    "#" + [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)).map((v) => Math.round(n > 0 ? v + ((255 - v) * n) / 100 : (v * (100 + n)) / 100).toString(16).padStart(2, "0")).join("").toUpperCase();
  return [0, 80, 60, 40, -25, -50].map((n) => THEME_NAMES.map((name, i) => ({ name: n ? `${name}${n > 0 ? "+" : ""}${n}` : name, color: n ? shade(base[i], n) : base[i] })));
}
