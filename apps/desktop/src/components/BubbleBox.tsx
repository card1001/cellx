// Bubble and box-and-whisker charts: drawn here, on axes of their own.
import type { ChartData } from "../api";
import { niceScale } from "./Chart";
import { SERIES_COLORS, seriesPaint } from "../chartLook";
import { errorBarNode, errorEnds } from "./ErrorBars";

/** Largest bubble across, as a share of the smaller side of the plot (Excel's). */
const BUBBLE_SHARE = 0.25;

interface Props {
  data: ChartData;
  /** The area to draw in, title and legend left out. */
  box: { x: number; y: number; w: number; h: number };
  zoom: number;
  fontSize: number;
  font: string;
  fmt(v: number): string;
  label(key: string, x: number, y: number, v: number, fill?: string, anchor?: "start" | "middle" | "end"): void;
  xTitle: string;
  yTitle: string;
}

/** The value axis of a box chart, as the core writes it to xlsx: from zero only
 *  when the values are not far from it. */
export function boxScale(min: number, max: number): { min: number; max: number; step: number } {
  let [lo, hi] = [min, max];
  if (lo > 0 && lo < (hi * 5) / 6) lo = 0;
  if (hi < 0 && hi > (lo * 5) / 6) hi = 0;
  if (lo >= hi) [lo, hi] = [Math.min(lo, 0), Math.max(hi, 0)];
  if (lo === hi) hi = lo + 1;
  const raw = (hi - lo) / 5;
  const mag = Math.pow(10, Math.floor(Math.log10(raw)));
  const norm = raw / mag;
  const step = (norm <= 1 ? 1 : norm <= 2 ? 2 : norm <= 2.5 ? 2.5 : norm <= 5 ? 5 : 10) * mag;
  return { min: Math.floor(lo / step) * step, max: Math.ceil(hi / step) * step, step };
}

const ticksOf = (s: { min: number; max: number; step: number }) => Array.from({ length: Math.round((s.max - s.min) / s.step) + 1 }, (_, i) => s.min + i * s.step);

/** The plot inside the labels and titles, with the gridlines and value axis. */
function frame(p: Props, scale: { min: number; max: number; step: number }) {
  const { box, zoom: z, fontSize: fs, font } = p;
  const labelW = Math.max(...[scale.min, scale.max].map((v) => p.fmt(v).length)) * fs * 0.62 + 10 * z;
  const left = box.x + labelW + (p.yTitle ? fs * 1.6 : 0);
  const plot = { x: left, y: box.y, w: Math.max(10, box.w - (left - box.x) - 14 * z), h: Math.max(10, box.h - (p.xTitle ? fs * 1.6 : 0) - 24 * z) };
  const y = (v: number) => plot.y + plot.h - ((v - scale.min) / (scale.max - scale.min)) * plot.h;
  const text = { fontSize: fs, fill: "#595959", fontFamily: font };
  const out: React.ReactNode[] = [];
  ticksOf(scale).forEach((t, i) => {
    out.push(
      <g key={`t${i}`}>
        <line x1={plot.x} x2={plot.x + plot.w} y1={y(t)} y2={y(t)} stroke="#D9D9D9" strokeWidth={z} />
        <text x={plot.x - 5 * z} y={y(t) + fs * 0.35} textAnchor="end" {...text}>
          {p.fmt(t)}
        </text>
      </g>,
    );
  });
  if (p.xTitle) out.push(<text key="bt" x={plot.x + plot.w / 2} y={plot.y + plot.h + 20 * z + fs * 1.1} textAnchor="middle" {...text}>{p.xTitle}</text>);
  if (p.yTitle) {
    const [tx, ty] = [box.x + fs * 1.2, plot.y + plot.h / 2];
    out.push(<text key="lt" x={tx} y={ty} transform={`rotate(-90 ${tx} ${ty})`} textAnchor="middle" {...text}>{p.yTitle}</text>);
  }
  return { plot, y, out, text };
}

export function boxNodes(p: Props): React.ReactNode[] {
  const { data, zoom: z, fontSize: fs } = p;
  const boxes = data.boxes ?? [];
  const all = boxes.flatMap((s) => s.flatMap((b) => (b ? [b] : [])));
  if (!all.length) return [];
  let [lo, hi] = [Infinity, -Infinity];
  for (const b of all) {
    lo = Math.min(lo, b.low, b.outliers[0] ?? b.low);
    hi = Math.max(hi, b.high, b.outliers[b.outliers.length - 1] ?? b.high);
  }
  const { plot, y, out, text } = frame(p, boxScale(lo, hi));
  const ns = boxes.length;
  const ng = data.categories.length;
  // A gap between groups, as in the file.
  const stride = ns + (ns > 1 && ng > 1 ? 1 : 0);
  const slot = plot.w / (ng * stride - (stride - ns));
  const center = (g: number, s: number) => plot.x + slot * (g * stride + s + 0.5);
  const every = Math.max(1, Math.ceil((ng * fs * 2.6) / plot.w));
  data.categories.forEach((name, g) => {
    const under = (key: string, x: number, t: string) =>
      out.push(<text key={key} x={x} y={plot.y + plot.h + 14 * z} textAnchor="middle" {...text}>{t}</text>);
    if (ng === 1 && !name) data.series.forEach((series, s) => under(`n${s}`, center(0, s), series.name));
    else if (g % every === 0) under(`c${g}`, center(g, (ns - 1) / 2), name);
  });
  const half = slot / 3;
  boxes.forEach((series, s) => {
    const color = SERIES_COLORS[s % SERIES_COLORS.length];
    const outlierColor = ns === 1 ? color : "#595959";
    series.forEach((b, g) => {
      if (!b) return;
      const x = center(g, s);
      const key = `${s}-${g}`;
      out.push(
        <path key={`w${key}`} className="box-whisker" d={`M${x},${y(b.high)}V${y(b.q3)}M${x},${y(b.q1)}V${y(b.low)}M${x - half / 2},${y(b.high)}h${half}M${x - half / 2},${y(b.low)}h${half}`} stroke="#404040" strokeWidth={z} fill="none" />,
        <rect key={`b${key}`} className="box-body" x={x - half} y={y(b.q3)} width={2 * half} height={y(b.q1) - y(b.q3)} fill={color} />,
        <line key={`m${key}`} className="box-median" x1={x - half} x2={x + half} y1={y(b.median)} y2={y(b.median)} stroke="#262626" strokeWidth={1.75 * z} />,
      );
      const r = 3.5 * z;
      out.push(<path key={`a${key}`} className="box-mean" d={`M${x - r},${y(b.mean) - r}l${2 * r},${2 * r}m0,${-2 * r}l${-2 * r},${2 * r}`} stroke="#262626" strokeWidth={z} fill="none" />);
      p.label(`al${key}`, x + r + 2 * z, y(b.mean) + fs * 0.35, b.mean, undefined, "start");
      b.outliers.forEach((v, i) => {
        out.push(<circle key={`o${key}-${i}`} className="box-outlier" cx={x} cy={y(v)} r={2.5 * z} fill="none" stroke={outlierColor} strokeWidth={z} />);
        p.label(`ol${key}-${i}`, x + 5 * z, y(v) + fs * 0.35, v, undefined, "start");
      });
    });
  });
  return out;
}

export function bubbleNodes(p: Props): React.ReactNode[] {
  const { data, zoom: z, fontSize: fs } = p;
  // Negative, zero and blank sizes are not drawn.
  const points = data.series.flatMap((s, si) =>
    s.values.flatMap((v, i) => {
      const x = data.x_values ? data.x_values[i] : i + 1;
      const size = s.sizes?.[i];
      return v === null || x === null || x === undefined || size === null || size === undefined || size <= 0 ? [] : [{ x, y: v, size, si, i }];
    }),
  );
  let [x0, x1, y0, y1, largest] = [0, 0, 0, 0, 0];
  for (const q of points) {
    [x0, x1] = [Math.min(x0, q.x), Math.max(x1, q.x)];
    [y0, y1] = [Math.min(y0, q.y), Math.max(y1, q.y)];
    largest = Math.max(largest, q.size);
  }
  const errors = (data.error_bars ?? []).flatMap((bar) =>
    points.filter((q) => q.si === bar.series).map((q) => ({ bar, q, ...errorEnds(bar, q.i, bar.x ? q.x : q.y) })),
  );
  for (const e of errors) {
    for (const end of [e.plus, e.minus]) {
      if (end === null) continue;
      if (e.bar.x) [x0, x1] = [Math.min(x0, end), Math.max(x1, end)];
      else [y0, y1] = [Math.min(y0, end), Math.max(y1, end)];
    }
  }
  const reach = (BUBBLE_SHARE / 2) * Math.max(0, Math.min(p.box.w, p.box.h - 24 * z));
  const radius = (size: number) => reach * Math.sqrt(size / largest);
  // Room for the bubbles: a step more at an end that one would cross.
  const room = (s: { min: number; max: number; step: number }, length: number, at: (q: (typeof points)[number]) => number) => {
    const units = (s.max - s.min) / Math.max(1, length);
    const low = points.some((q) => at(q) - radius(q.size) * units < s.min);
    const high = points.some((q) => at(q) + radius(q.size) * units > s.max);
    return { min: s.min - (low ? s.step : 0), max: s.max + (high ? s.step : 0), step: s.step };
  };
  const ys = room(niceScale(y0, y1), p.box.h - 24 * z, (q) => q.y);
  const { plot, y, out, text } = frame(p, ys);
  const xs = room(niceScale(x0, x1), plot.w, (q) => q.x);
  const xPos = (v: number) => plot.x + ((v - xs.min) / (xs.max - xs.min)) * plot.w;
  ticksOf(xs).forEach((t, i) => {
    out.push(<text key={`x${i}`} x={xPos(t)} y={plot.y + plot.h + 14 * z} textAnchor="middle" {...text}>{p.fmt(t)}</text>);
  });
  out.push(
    <line key="ax" x1={plot.x} x2={plot.x + plot.w} y1={y(0)} y2={y(0)} stroke="#BFBFBF" strokeWidth={z} />,
    <line key="ay" x1={xPos(0)} x2={xPos(0)} y1={plot.y} y2={plot.y + plot.h} stroke="#BFBFBF" strokeWidth={z} />,
  );
  for (const q of points) {
    out.push(<circle key={`u${q.si}-${q.i}`} className="bubble" cx={xPos(q.x)} cy={y(q.y)} r={radius(q.size)} fill={seriesPaint(data, q.si, "Bubble", q.i).color} fillOpacity={0.75} />);
    p.label(`dl${q.si}-${q.i}`, xPos(q.x), y(q.y) + fs * 0.35, q.y, "#262626");
  }
  for (const e of errors) {
    const at = e.bar.x ? xPos : y;
    const ends = [e.plus, e.minus].map((end) => (end === null ? null : at(end)));
    out.push(errorBarNode(`e${e.q.si}-${e.bar.x}-${e.q.i}`, !e.bar.x, e.bar.x ? y(e.q.y) : xPos(e.q.x), at(e.c), ends, e.bar.cap, z));
  }
  return out;
}
