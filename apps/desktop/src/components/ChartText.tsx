// Text of charts: fonts of titles, axes and legends, and what data labels say.
import type { AreaLook, ChartData, LabelLook, TextLook } from "../api";
import { axisFormat } from "../chartLook";
import { dashArray } from "../chartScale";

export const FONT = '"맑은 고딕", "Malgun Gothic", sans-serif';

export interface TextStyle {
  fontSize: number;
  fill: string;
  fontFamily: string;
  fontWeight?: "bold";
}

/** CellX's own sizes, and those Excel has for the same text: a size in points
 *  is drawn in that proportion, so that a chart keeps its look when the size is
 *  the one it had without a setting. */
const SIZES = { text: [11, 9], axisTitle: [11, 10], title: [14, 14] } as const;

export function textStyle(look: TextLook | undefined, zoom: number, kind: keyof typeof SIZES = "text", fill = "#595959"): TextStyle {
  const [px, pt] = SIZES[kind];
  const style: TextStyle = { fontSize: look?.size ? (look.size / pt) * px * zoom : px * zoom, fill: look?.color ?? fill, fontFamily: FONT };
  if (look?.bold) style.fontWeight = "bold";
  return style;
}

/** The labels of a series, or null when it has none. */
export function labelsOf(data: ChartData, dataLabels: boolean | undefined, series?: number): LabelLook | null {
  const look = data.look;
  if (series === undefined) return dataLabels ? (look?.labels ?? look?.series.find((s) => s?.labels)?.labels ?? { value: true }) : null;
  return look?.series[series]?.labels ?? (dataLabels ? (look?.labels ?? { value: true }) : null);
}

const plain = (v: number) => v.toLocaleString("ko-KR", { maximumFractionDigits: 2 });

/** What a label says, in Excel's order. `total`: of a pie. */
export function labelText(look: LabelLook, v: number, series: string, category: string, total?: number): string {
  const format = axisFormat(look.format) ?? null;
  const share = look.percent && total ? Math.max(0, v) / total : null;
  const parts = [
    look.series ? series : null,
    look.category ? category : null,
    look.value ? (format ?? plain)(v) : null,
    // The number format is that of the value when both are shown.
    share === null ? null : format && !look.value ? format(share) : `${Math.round(share * 100)}%`,
  ];
  return parts.filter((p) => p !== null && p !== "").join(look.separator ?? ", ");
}

/** Where a label goes for each place its chart kind has. */
export interface LabelPlace {
  x: number;
  y: number;
  anchor?: "start" | "middle" | "end";
  fill?: string;
}

export interface LabelSpot {
  series: number;
  point: number;
  total?: number;
  /** The place CellX uses without a setting. */
  usual?: string;
  at?(place: string, fontSize: number): LabelPlace | null;
}

/** Places around a point, `gap` away from it. */
export const around = (x: number, y: number, gap: number) => (place: string, fs: number): LabelPlace | null =>
  place === "t" ? { x, y: y - gap }
  : place === "b" ? { x, y: y + gap + fs * 0.8 }
  : place === "l" ? { x: x - gap, y: y + fs * 0.35, anchor: "end" }
  : place === "r" ? { x: x + gap, y: y + fs * 0.35, anchor: "start" }
  : place === "ctr" ? { x, y: y + fs * 0.35 }
  : null;

export function labelNode(key: string, p: LabelPlace, text: string, style: TextStyle): React.ReactNode {
  const lines = text.split("\n");
  return (
    <text key={key} className="chart-label" x={p.x} y={p.y} textAnchor={p.anchor ?? "middle"} fontSize={style.fontSize} fill={style.fill} fontFamily={style.fontFamily} fontWeight={style.fontWeight} data-part="labels">
      {lines.length === 1 ? text : lines.map((l, i) => <tspan key={i} x={p.x} dy={i ? style.fontSize * 1.2 : 0}>{l}</tspan>)}
    </text>
  );
}

/** The fill and border of the chart or plot area; null when it has neither. */
export function areaNode(key: string, look: AreaLook | undefined, box: { x: number; y: number; w: number; h: number }, zoom: number, part: string): React.ReactNode {
  const line = look?.line && look.line !== "none" ? look.line : undefined;
  if (!line && !look?.fill) return null;
  const width = (look?.line_width ?? 1) * zoom;
  const edge = line ? { stroke: line, strokeWidth: width, strokeDasharray: dashArray(look?.dash, width) } : {};
  // The border of the chart lies inside it.
  const inset = part === "chart" && line ? width / 2 : 0;
  return <rect key={key} className={`chart-${part}-area`} x={box.x + inset} y={box.y + inset} width={Math.max(0, box.w - 2 * inset)} height={Math.max(0, box.h - 2 * inset)} fill={look?.fill ?? "none"} {...edge} data-part={part} />;
}
