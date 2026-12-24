// Markers of line, scatter and radar charts, and the legend in its place.
import type { Paint } from "../chartLook";
import { dashArray } from "../chartScale";
import type { TextStyle } from "./ChartText";

/** A marker of `size` points around a point. A size of 5 is drawn as large as
 *  CellX's own circles in scatter charts. */
export function markerNode(p: { key: string; symbol: string; x: number; y: number; size: number; color: string; zoom: number; part?: string }): React.ReactNode {
  const { x, y, color } = p;
  const r = p.size * 0.7 * p.zoom;
  const lines = { stroke: color, strokeWidth: Math.max(1, r * 0.35), fill: "none" };
  const common = { className: "chart-marker", "data-part": p.part };
  switch (p.symbol) {
    case "square":
      return <rect key={p.key} {...common} x={x - r} y={y - r} width={2 * r} height={2 * r} fill={color} />;
    case "diamond":
      return <path key={p.key} {...common} d={`M${x},${y - r}L${x + r},${y}L${x},${y + r}L${x - r},${y}Z`} fill={color} />;
    case "triangle":
      return <path key={p.key} {...common} d={`M${x},${y - r}L${x + r},${y + r}L${x - r},${y + r}Z`} fill={color} />;
    case "x":
      return <path key={p.key} {...common} d={`M${x - r},${y - r}L${x + r},${y + r}M${x + r},${y - r}L${x - r},${y + r}`} {...lines} />;
    case "plus":
      return <path key={p.key} {...common} d={`M${x},${y - r}V${y + r}M${x - r},${y}H${x + r}`} {...lines} />;
    case "star":
      return <path key={p.key} {...common} d={`M${x},${y - r}V${y + r}M${x - r},${y - r}L${x + r},${y + r}M${x + r},${y - r}L${x - r},${y + r}`} {...lines} />;
    case "dash":
      return <rect key={p.key} {...common} x={x - r} y={y - r * 0.25} width={2 * r} height={r * 0.5} fill={color} />;
    case "dot":
      return <rect key={p.key} {...common} x={x - r * 0.5} y={y - r * 0.25} width={r} height={r * 0.5} fill={color} />;
    default:
      return <circle key={p.key} {...common} cx={x} cy={y} r={r} fill={color} />;
  }
}

/** The line of a series: one path for each run without a gap, and over it the
 *  segments of points with a line of their own (a segment leads to its point). */
export function lineNodes(p: { key: string; points: (readonly [number, number] | null)[]; paint(i?: number): Paint; zoom: number; part(i?: number): string }): React.ReactNode[] {
  const { points, zoom: z } = p;
  const whole = p.paint();
  const style = (q: Paint) => {
    const strokeWidth = (q.width ?? 2.25) * z;
    return { fill: "none", stroke: q.color, strokeWidth, strokeDasharray: dashArray(q.dash, strokeWidth), strokeLinejoin: "round" as const };
  };
  const own = points.map((pt, i) => {
    const before = points[i - 1];
    if (!pt || !before) return null;
    const q = p.paint(i);
    return q.color === whole.color && q.width === whole.width && q.dash === whole.dash ? null : { q, d: `M${before[0]},${before[1]}L${pt[0]},${pt[1]}` };
  });
  const segs: string[] = [];
  let cur = "";
  points.forEach((pt, i) => {
    // The pen goes up for a gap, and for a segment drawn by itself.
    if (!pt || own[i]) {
      if (cur.includes("L")) segs.push(cur);
      else if (cur && !pt) segs.push(cur);
      cur = pt ? `M${pt[0]},${pt[1]}` : "";
    } else cur += `${cur ? "L" : "M"}${pt[0]},${pt[1]}`;
  });
  if (cur) segs.push(cur);
  return [
    ...segs.map((d, k) => <path key={`${p.key}-${k}`} d={d} {...style(whole)} data-part={p.part()} />),
    ...own.map((o, i) => o && <path key={`${p.key}s${i}`} d={o.d} {...style(o.q)} data-part={p.part(i)} />),
  ];
}

export interface LegendItem {
  name: string;
  color: string;
  border?: string;
  part?: string;
}

/** The room a legend takes from the chart, by side. */
export function legendRoom(place: string, items: LegendItem[], area: { w: number }, fs: number, zoom: number): { top: number; right: number; bottom: number; left: number } {
  const none = { top: 0, right: 0, bottom: 0, left: 0 };
  if (place === "b") return { ...none, bottom: 11 * zoom + fs };
  if (place === "t") return { ...none, top: 11 * zoom + fs };
  const longest = items.reduce((a, it) => Math.max(a, it.name.length), 0);
  const w = Math.min(area.w * 0.4, 9 * zoom + 4 * zoom + longest * fs * 0.75 + 16 * zoom);
  return place === "l" ? { ...none, left: w } : { ...none, right: w };
}

/** `box`: what is left of the chart under the title, the legend's room included. */
export function legendNodes(p: { place: string; items: LegendItem[]; box: { x: number; y: number; w: number; h: number }; width: number; height: number; text: TextStyle; zoom: number }): React.ReactNode[] {
  const { items, zoom: z, box, text } = p;
  const fs = text.fontSize;
  const sw = 9 * z;
  const item = (it: LegendItem, i: number, x: number, y: number) => (
    <g key={`lg${i}`} data-part="legend">
      <rect x={x} y={y - sw / 2} width={sw} height={sw} fill={it.color} stroke={it.border} />
      <text x={x + sw + 4 * z} y={y + fs * 0.35} {...text}>
        {it.name}
      </text>
    </g>
  );
  if (p.place === "b" || p.place === "t") {
    const widths = items.map((it) => sw + 4 * z + it.name.length * fs * 0.75 + 12 * z);
    const total = widths.reduce((a, b) => a + b, 0);
    let x = Math.max(4 * z, (p.width - total) / 2);
    const y = p.place === "b" ? p.height - (11 * z + fs) / 2 - 2 * z : box.y + (11 * z + fs) / 2 - 2 * z;
    return items.map((it, i) => {
      const node = item(it, i, x, y);
      x += widths[i];
      return node;
    });
  }
  const line = fs * 1.6;
  const room = legendRoom(p.place, items, { w: p.width }, fs, z);
  const x = p.place === "l" ? 8 * z : p.width - room.right + 6 * z;
  // As many as fit; the rest would run out of the chart.
  const shown = items.slice(0, Math.max(1, Math.floor((box.h - 8 * z) / line)));
  const top = p.place === "tr" ? box.y : box.y + Math.max(0, (box.h - shown.length * line) / 2);
  return shown.map((it, i) => item(it, i, x, top + line * (i + 0.5)));
}
