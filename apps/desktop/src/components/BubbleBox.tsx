// Bubble and box-and-whisker charts: drawn here, on axes of their own.
import type { AxisLook, ChartData } from "../api";
import { niceScale } from "./Chart";
import { axisFormat, SERIES_COLORS, seriesPaint } from "../chartLook";
import { axisScale, dashArray, gridLine, MAJOR_GRID, MINOR_GRID, minorTicksOf, type Scale } from "../chartScale";
import { around, textStyle, type LabelSpot } from "./ChartText";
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
  label(key: string, x: number, y: number, v: number, fill?: string, anchor?: "start" | "middle" | "end", spot?: LabelSpot): void;
  plotNode(box: { x: number; y: number; w: number; h: number }): React.ReactNode;
  xTitle: string;
  yTitle: string;
  part(series: number, point?: number): string;
}

/** The formatting of an axis these charts draw: no logarithms, and never reversed. */
const plain = (scale: Scale, look: AxisLook | undefined) =>
  axisScale(scale, look && { ...look, log: undefined, reversed: undefined }, (span) => niceScale(0, span).step, 0, 0);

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

const ticksOf = (s: Scale) => Array.from({ length: Math.floor((s.max - s.min) / s.step + 1e-9) + 1 }, (_, i) => s.min + i * s.step);

/** Fixed bounds can leave out part of the data; it is cut off at the plot. */
function cut(p: Props, plot: { x: number; y: number; w: number; h: number }, out: React.ReactNode[], from: number): void {
  if (![p.data.look?.value_axis, p.data.look?.x_axis].some((a) => a?.min !== undefined || a?.max !== undefined)) return;
  const drawn = out.splice(from);
  out.push(<svg key="plot" className="chart-clip" x={plot.x} y={plot.y} width={plot.w} height={plot.h} viewBox={`${plot.x} ${plot.y} ${plot.w} ${plot.h}`} overflow="hidden">{drawn}</svg>);
}

/** The plot inside the labels and titles, with the gridlines and value axis. */
function frame(p: Props, scale: { min: number; max: number; step: number }) {
  const { box, zoom: z } = p;
  const [look, xLook] = [p.data.look?.value_axis, p.data.look?.x_axis];
  const [valueText, text] = [textStyle(look?.text, z), textStyle(xLook?.text, z)];
  const [xTitle, yTitle] = [textStyle(xLook?.title, z, "axisTitle"), textStyle(look?.title, z, "axisTitle")];
  const fs = valueText.fontSize;
  const [major, minor] = [gridLine(look?.major_grid, true, MAJOR_GRID, z), gridLine(look?.minor_grid, false, MINOR_GRID, z)];
  const fmt = axisFormat(look?.format) ?? p.fmt;
  const labelW = look?.hidden ? 14 * z : Math.max(...(look ? ticksOf(scale) : [scale.min, scale.max]).map((v) => fmt(v).length)) * fs * 0.62 + 10 * z;
  const left = box.x + labelW + (p.yTitle ? yTitle.fontSize * 1.6 : 0);
  const plot = { x: left, y: box.y, w: Math.max(10, box.w - (left - box.x) - 14 * z), h: Math.max(10, box.h - (p.xTitle ? xTitle.fontSize * 1.6 : 0) - (13 * z + text.fontSize)) };
  const y = (v: number) => plot.y + plot.h - ((v - scale.min) / (scale.max - scale.min)) * plot.h;
  const out: React.ReactNode[] = [p.plotNode(plot)];
  if (minor) minorTicksOf(scale).forEach((t, i) => out.push(<line key={`mg${i}`} x1={plot.x} x2={plot.x + plot.w} y1={y(t)} y2={y(t)} {...minor} data-part="grid:value:minor" />));
  ticksOf(scale).forEach((t, i) => {
    out.push(
      <g key={`t${i}`}>
        {major && <line x1={plot.x} x2={plot.x + plot.w} y1={y(t)} y2={y(t)} {...major} data-part="grid:value:major" />}
        {!look?.hidden && (
          <text x={plot.x - 5 * z} y={y(t) + fs * 0.35} textAnchor="end" {...valueText} data-part="axis:value">
            {fmt(t)}
          </text>
        )}
      </g>,
    );
  });
  if (p.xTitle) out.push(<text key="bt" x={plot.x + plot.w / 2} y={plot.y + plot.h + (9 * z + text.fontSize) + xTitle.fontSize * 1.1} textAnchor="middle" {...xTitle} data-part="axis:category">{p.xTitle}</text>);
  if (p.yTitle) {
    const [tx, ty] = [box.x + yTitle.fontSize * 1.2, plot.y + plot.h / 2];
    out.push(<text key="lt" x={tx} y={ty} transform={`rotate(-90 ${tx} ${ty})`} textAnchor="middle" {...yTitle} data-part="axis:value">{p.yTitle}</text>);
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
  const { plot, y, out, text } = frame(p, plain(boxScale(lo, hi), data.look?.value_axis));
  const ns = boxes.length;
  const ng = data.categories.length;
  // A gap between groups, as in the file.
  const stride = ns + (ns > 1 && ng > 1 ? 1 : 0);
  const slot = plot.w / (ng * stride - (stride - ns));
  const center = (g: number, s: number) => plot.x + slot * (g * stride + s + 0.5);
  const every = Math.max(1, Math.ceil((ng * fs * 2.6) / plot.w));
  data.categories.forEach((name, g) => {
    const under = (key: string, x: number, t: string) =>
      out.push(<text key={key} x={x} y={plot.y + plot.h + (3 * z + text.fontSize)} textAnchor="middle" {...text} data-part="axis:category">{t}</text>);
    if (data.look?.x_axis.hidden) return;
    if (ng === 1 && !name) data.series.forEach((series, s) => under(`n${s}`, center(0, s), series.name));
    else if (g % every === 0) under(`c${g}`, center(g, (ns - 1) / 2), name);
  });
  const half = slot / 3;
  const first = out.length;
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
  cut(p, plot, out, first);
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
  // Bounds of the formatting are kept as they are.
  const ys = plain(room(niceScale(y0, y1), p.box.h - 24 * z, (q) => q.y), data.look?.value_axis);
  const { plot, y, out, text } = frame(p, ys);
  const xLook = data.look?.x_axis;
  const xs = plain(room(niceScale(x0, x1), plot.w, (q) => q.x), xLook);
  const xFmt = axisFormat(xLook?.format) ?? p.fmt;
  const xPos = (v: number) => plot.x + ((v - xs.min) / (xs.max - xs.min)) * plot.w;
  const upright = (key: string, t: number, line: ReturnType<typeof gridLine>, which: string) =>
    out.push(<line key={key} x1={xPos(t)} x2={xPos(t)} y1={plot.y} y2={plot.y + plot.h} {...line} data-part={`grid:category:${which}`} />);
  const [xMajor, xMinor] = [gridLine(xLook?.major_grid, false, MAJOR_GRID, z), gridLine(xLook?.minor_grid, false, MINOR_GRID, z)];
  if (xMinor) minorTicksOf(xs).forEach((t, i) => upright(`xm${i}`, t, xMinor, "minor"));
  if (xMajor) ticksOf(xs).forEach((t, i) => upright(`xg${i}`, t, xMajor, "major"));
  if (!xLook?.hidden) ticksOf(xs).forEach((t, i) => {
    out.push(<text key={`x${i}`} x={xPos(t)} y={plot.y + plot.h + (3 * z + text.fontSize)} textAnchor="middle" {...text} data-part="axis:category">{xFmt(t)}</text>);
  });
  // The axes cross at zero, or at the end nearest to it.
  const near = (s: Scale) => Math.min(s.max, Math.max(s.min, 0));
  if (!xLook?.hidden) out.push(<line key="ax" x1={plot.x} x2={plot.x + plot.w} y1={y(near(ys))} y2={y(near(ys))} stroke="#BFBFBF" strokeWidth={z} data-part="axis:category" />);
  if (!data.look?.value_axis.hidden) out.push(<line key="ay" x1={xPos(near(xs))} x2={xPos(near(xs))} y1={plot.y} y2={plot.y + plot.h} stroke="#BFBFBF" strokeWidth={z} data-part="axis:value" />);
  const first = out.length;
  for (const q of points) {
    const paint = seriesPaint(data, q.si, "Bubble", q.i);
    const edge = (paint.width ?? 1) * z;
    out.push(<circle key={`u${q.si}-${q.i}`} className="bubble" cx={xPos(q.x)} cy={y(q.y)} r={radius(q.size)} fill={paint.color} fillOpacity={0.75} stroke={paint.outline} strokeWidth={paint.outline && edge} strokeDasharray={dashArray(paint.dash, edge)} data-part={p.part(q.si, q.i)} />);
    p.label(`dl${q.si}-${q.i}`, xPos(q.x), y(q.y) + fs * 0.35, q.y, "#262626", "middle", {
      series: q.si,
      point: q.i,
      usual: "ctr",
      at: (place, f) => {
        const spot = around(xPos(q.x), y(q.y), place === "ctr" ? 0 : radius(q.size) + 3 * z)(place, f);
        return spot && { ...spot, fill: place === "ctr" ? "#262626" : undefined };
      },
    });
  }
  for (const e of errors) {
    const at = e.bar.x ? xPos : y;
    const ends = [e.plus, e.minus].map((end) => (end === null ? null : at(end)));
    out.push(errorBarNode(`e${e.q.si}-${e.bar.x}-${e.q.i}`, !e.bar.x, e.bar.x ? y(e.q.y) : xPos(e.q.x), at(e.c), ends, e.bar.cap, z));
  }
  cut(p, plot, out, first);
  return out;
}
