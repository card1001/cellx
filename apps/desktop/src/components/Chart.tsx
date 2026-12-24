// Charts: an SVG renderer for Excel's basic chart types and the layer that places,
// moves and resizes them over the grid.
import { tr } from "../i18n";
import { useEffect, useRef, useState } from "react";
import { api, type Chart, type ChartData, type ChartGrouping, type ChartKind, type WaterfallColors } from "../api";
import type { OverlayGeometry } from "../grid/Grid";
import { boxNodes, bubbleNodes } from "./BubbleBox";
import { errorBarNode, errorEnds } from "./ErrorBars";
import { axisFormat, fixedScale, seriesPaint, visibleLook } from "../chartLook";
import { DOWN_FILL, funnelNodes, groupColor, hasVolume, nodeName, noteText, stockNodes, stockSeries, treemapNodes, UP_FILL } from "./Chart3";
import { axisLevels, levelNodes } from "./PivotChart";
import { radarNodes, WATERFALL_COLORS, waterfallColor } from "./ChartKinds";

export const CHART_KINDS: { kind: ChartKind; label: string; icon: string }[] = [
  { kind: "Column", label: "세로 막대형", icon: "▮▮" },
  { kind: "Bar", label: "가로 막대형", icon: "▬" },
  { kind: "Line", label: "꺾은선형", icon: "📈" },
  { kind: "Pie", label: "원형", icon: "◔" },
  { kind: "Doughnut", label: "도넛형", icon: "◎" },
  { kind: "Area", label: "영역형", icon: "◭" },
  { kind: "Scatter", label: "분산형", icon: "⁘" },
  { kind: "Radar", label: "방사형", icon: "⬠" },
  { kind: "Histogram", label: "히스토그램", icon: "▟▙" },
  { kind: "Waterfall", label: "폭포", icon: "▖▘" },
  { kind: "Bubble", label: "거품형", icon: "∘○" },
  { kind: "BoxPlot", label: "상자 수염", icon: "╂╂" },
  { kind: "StockHlc", label: "주식형(고가-저가-종가)", icon: "┼┼" },
  { kind: "StockOhlc", label: "주식형(시가-고가-저가-종가)", icon: "╪╪" },
  { kind: "StockVhlc", label: "주식형(거래량-고가-저가-종가)", icon: "▮┼" },
  { kind: "StockVohlc", label: "주식형(거래량-시가-고가-저가-종가)", icon: "▮╪" },
  { kind: "Funnel", label: "깔때기", icon: "▼" },
  { kind: "Treemap", label: "트리맵", icon: "▦" },
];

/** Kinds Excel can stack; the others ignore the grouping. */
export const STACKABLE_KINDS: ChartKind[] = ["Column", "Bar", "Line", "Area"];

/** Kinds with a linear trendline when not stacked. */
export const TRENDLINE_KINDS: ChartKind[] = [...STACKABLE_KINDS, "Scatter"];

/** Round axis bounds and a step like Excel's automatic scale. */
export function niceScale(min: number, max: number, ticks = 5): { min: number; max: number; step: number } {
  if (!Number.isFinite(min) || !Number.isFinite(max)) return { min: 0, max: 1, step: 0.2 };
  if (min > 0) min = 0;
  if (max < 0) max = 0;
  if (min === max) max = min + 1;
  const raw = (max - min) / ticks;
  const mag = Math.pow(10, Math.floor(Math.log10(raw)));
  const norm = raw / mag;
  const step = (norm <= 1 ? 1 : norm <= 2 ? 2 : norm <= 2.5 ? 2.5 : norm <= 5 ? 5 : 10) * mag;
  return { min: Math.floor(min / step) * step, max: Math.ceil(max / step) * step, step };
}

const lowest = (values: number[], start: number) => values.reduce((a, v) => Math.min(a, v), start);
const highest = (values: number[], start: number) => values.reduce((a, v) => Math.max(a, v), start);

function fmt(n: number): string {
  const a = Math.abs(n);
  if (a >= 1e9) return `${+(n / 1e9).toFixed(1)}B`;
  if (a >= 1e6) return `${+(n / 1e6).toFixed(1)}M`;
  return n.toLocaleString("ko-KR", { maximumFractionDigits: 2 });
}

const FONT = '"맑은 고딕", "Malgun Gothic", sans-serif';

/** Drops the series and points in hidden rows or columns, as Excel draws only
 *  visible cells, and maps per-series settings to the series that remain. */
export function visibleChartData(data: ChartData, seriesKinds?: (ChartKind | null)[], secondaryAxisSeries?: number[]) {
  const hiddenSeries = new Set(data.hidden_series ?? []);
  const hiddenPoints = new Set(data.hidden_points ?? []);
  if (!hiddenSeries.size && !hiddenPoints.size) return { data, seriesKinds, secondaryAxisSeries };
  const keepPoint = (_: unknown, i: number) => !hiddenPoints.has(i);
  const kept = data.series.map((_, i) => i).filter((i) => !hiddenSeries.has(i));
  return {
    data: {
      ...data,
      categories: data.categories.filter(keepPoint),
      x_values: data.x_values ? data.x_values.filter(keepPoint) : null,
      series: kept.map((i) => ({ ...data.series[i], values: data.series[i].values.filter(keepPoint), sizes: data.series[i].sizes?.filter(keepPoint) })),
      waterfall: data.waterfall?.filter(keepPoint),
      error_bars: data.error_bars?.flatMap((b) => {
        const series = kept.indexOf(b.series);
        return series < 0 ? [] : [{ ...b, series, plus: b.plus.filter(keepPoint), minus: b.minus.filter(keepPoint) }];
      }),
      look: visibleLook(data.look, kept, hiddenPoints),
      pivot: data.pivot && { ...data.pivot, levels: data.pivot.levels.map((l) => l.filter(keepPoint)) },
      hidden_series: [],
      hidden_points: [],
    },
    seriesKinds: seriesKinds && kept.map((i) => seriesKinds[i] ?? null),
    secondaryAxisSeries: secondaryAxisSeries && kept.flatMap((i, j) => (secondaryAxisSeries.includes(i) ? [j] : [])),
  };
}

export interface ChartSettings {
  kind: ChartKind;
  legend: boolean;
  trendline?: boolean;
  seriesKinds?: (ChartKind | null)[];
  secondaryAxisSeries?: number[];
  secondaryAxisMin?: number | null;
  secondaryAxisMax?: number | null;
  grouping?: ChartGrouping;
  dataLabels?: boolean;
  categoryAxisTitle?: string;
  valueAxisTitle?: string;
  waterfallColors?: WaterfallColors;
}

/** Everything about a chart that `ChartSvg` draws, for the sheet, printing and dashboards alike. */
export function chartSettings(c: Chart): ChartSettings {
  return {
    kind: c.kind,
    legend: c.legend,
    trendline: c.trendline,
    seriesKinds: c.series_kinds,
    secondaryAxisSeries: c.secondary_axis_series,
    secondaryAxisMin: c.secondary_axis_min,
    secondaryAxisMax: c.secondary_axis_max,
    grouping: c.grouping,
    dataLabels: c.data_labels,
    categoryAxisTitle: c.category_axis_title,
    valueAxisTitle: c.value_axis_title,
    waterfallColors: c.waterfall_colors,
  };
}

/** Where each point of a series starts and ends on the value axis. */
export type Span = { from: number; to: number } | null;

/** Spans of series stacked on each other. Bars pile positive and negative
 *  values apart, lines and areas add everything up. A 100% stack divides by
 *  the sum of the absolute values, as Excel does. */
export function stackSpans(series: (number | null)[][], percent: boolean, split: boolean): Span[][] {
  const n = Math.max(0, ...series.map((s) => s.length));
  const total = Array.from({ length: n }, (_, i) => series.reduce((a, s) => a + Math.abs(s[i] ?? 0), 0));
  const up = new Array<number>(n).fill(0);
  const down = new Array<number>(n).fill(0);
  // Rounded so that shares adding up to 1.0000000000000002 do not stretch the axis.
  const share = (v: number, i: number) => (percent ? (total[i] ? Math.round((v / total[i]) * 1e12) / 1e12 : 0) : v);
  return series.map((s) =>
    s.map((v, i) => {
      if (v === null) return null;
      const pile = split && v < 0 ? down : up;
      const from = pile[i];
      pile[i] += v;
      return { from: share(from, i), to: share(pile[i], i) };
    }),
  );
}

/** A label color that can be read on a series color. */
function onColor(hex: string): string {
  if (!hex.startsWith("#")) return "#404040";
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
  return r * 0.299 + g * 0.587 + b * 0.114 > 150 ? "#262626" : "#fff";
}

const labelText = (v: number) => v.toLocaleString("ko-KR", { maximumFractionDigits: 2 });

export function ChartSvg(props: ChartSettings & { data: ChartData; width: number; height: number; zoom?: number }) {
  const { width: W, height: H } = props;
  // A stock chart short of a series (or with one hidden) is drawn as lines.
  const short = (stockSeries(props.kind) ?? 0) > 0
    && props.data.series.length - (props.data.hidden_series?.length ?? 0) !== stockSeries(props.kind);
  const kind: ChartKind = short ? "Line" : props.kind;
  const stock = stockSeries(kind) !== null;
  const note = noteText(short ? "stock_count" : props.data.note);
  const visible = visibleChartData(props.data, props.seriesKinds, props.secondaryAxisSeries);
  const data = visible.data;
  const kindFor = (index: number): ChartKind => visible.seriesKinds?.[index] ?? kind;
  const secondary = new Set(visible.secondaryAxisSeries ?? []);
  const z = props.zoom ?? 1;
  const fs = 11 * z;
  const titleH = (data.title ? 30 * z : 10 * z) + (note ? 18 * z : 0);
  const legendH = props.legend ? 22 * z : 0;
  const pie = kind === "Pie" || kind === "Doughnut";
  const fallColors = props.waterfallColors ?? WATERFALL_COLORS;
  const items: { name: string; color: string; border?: string }[] = stock
    ? [
        ...(hasVolume(kind) && data.series[0] ? [{ name: data.series[0].name, color: seriesPaint(data, 0, "Column").color }] : []),
        ...(kind === "StockOhlc" || kind === "StockVohlc"
          ? [{ name: tr("상승"), color: UP_FILL, border: DOWN_FILL }, { name: tr("하락"), color: DOWN_FILL }]
          : [{ name: data.series[data.series.length - 1]?.name ?? "", color: DOWN_FILL }]),
      ]
    : kind === "Treemap"
    ? (data.tree ?? []).map((n, i) => ({ name: nodeName(n), color: groupColor(i) }))
    : kind === "Waterfall"
    ? [{ name: tr("증가"), color: fallColors.up }, { name: tr("감소"), color: fallColors.down }, { name: tr("총계"), color: fallColors.total }]
    : pie
    ? data.categories.map((c, i) => ({ name: c, color: seriesPaint(data, 0, kind, i).color }))
    : data.series.map((s, i) => ({ name: s.name, color: seriesPaint(data, i, kindFor(i)).color }));
  const out: React.ReactNode[] = [];
  // Drawn last, so that no later series covers them.
  const labels: React.ReactNode[] = [];
  const label = (key: string, x: number, y: number, v: number, fill = "#404040", anchor: "start" | "middle" | "end" = "middle") => {
    if (!props.dataLabels) return;
    labels.push(
      <text key={key} className="chart-label" x={x} y={y} textAnchor={anchor} fontSize={fs} fill={fill} fontFamily={FONT}>
        {labelText(v)}
      </text>,
    );
  };

  if (pie) {
    const s = data.series[0];
    const vals = (s?.values ?? []).map((v) => Math.max(0, v ?? 0));
    const total = vals.reduce((a, b) => a + b, 0) || 1;
    const cx = W / 2;
    const cy = titleH + (H - titleH - legendH) / 2;
    const r = Math.max(10, Math.min(W, H - titleH - legendH) / 2 - 12 * z);
    const inner = kind === "Doughnut" ? r * 0.5 : 0;
    let a0 = -Math.PI / 2;
    vals.forEach((v, i) => {
      const a1 = a0 + (v / total) * Math.PI * 2;
      const large = a1 - a0 > Math.PI ? 1 : 0;
      const p = (a: number, rr: number) => `${cx + rr * Math.cos(a)},${cy + rr * Math.sin(a)}`;
      const d =
        vals.length === 1 || v === total
          ? `M${cx - r},${cy}a${r},${r} 0 1,0 ${2 * r},0a${r},${r} 0 1,0 ${-2 * r},0` +
            (inner ? `M${cx - inner},${cy}a${inner},${inner} 0 1,1 ${2 * inner},0a${inner},${inner} 0 1,1 ${-2 * inner},0` : "")
          : inner
            ? `M${p(a0, r)}A${r},${r} 0 ${large} 1 ${p(a1, r)}L${p(a1, inner)}A${inner},${inner} 0 ${large} 0 ${p(a0, inner)}Z`
            : `M${cx},${cy}L${p(a0, r)}A${r},${r} 0 ${large} 1 ${p(a1, r)}Z`;
      const slice = seriesPaint(data, 0, kind, i);
      out.push(<path key={`p${i}`} d={d} fill={slice.color} stroke={slice.outline ?? "#fff"} strokeWidth={(slice.width ?? 1.5) * z} fillRule="evenodd" />);
      if (s?.values[i] != null) {
        const mid = (a0 + a1) / 2;
        const lr = inner ? (r + inner) / 2 : r * 0.78;
        label(`pl${i}`, cx + lr * Math.cos(mid), cy + lr * Math.sin(mid) + fs * 0.35, s.values[i]!, onColor(slice.color));
      }
      a0 = a1;
    });
  } else if (stock || kind === "Funnel" || kind === "Treemap") {
    const box = { x: 0, y: titleH, w: W, h: Math.max(10, H - titleH - legendH) };
    const at = { data, box, zoom: z, fontSize: fs, font: FONT, fmt, label };
    out.push(...(stock ? stockNodes({ ...at, kind }) : kind === "Funnel" ? funnelNodes(at) : treemapNodes({ ...at, dataLabels: !!props.dataLabels })));
  } else if (kind === "Radar") {
    out.push(...radarNodes({ data, box: { x: 0, y: titleH, w: W, h: Math.max(10, H - titleH - legendH) }, zoom: z, fontSize: fs, font: FONT, fmt, label }));
  } else if (kind === "Bubble" || kind === "BoxPlot") {
    const nodes = kind === "Bubble" ? bubbleNodes : boxNodes;
    const box = { x: 0, y: titleH, w: W, h: Math.max(10, H - titleH - legendH) };
    out.push(...nodes({ data, box, zoom: z, fontSize: fs, font: FONT, fmt, label, xTitle: props.categoryAxisTitle ?? "", yTitle: props.valueAxisTitle ?? "" }));
  } else {
    const horizontal = kind === "Bar";
    // Series of the chart's own kind are stacked, separately on each axis.
    const grouping = STACKABLE_KINDS.includes(kind) ? (props.grouping ?? "Clustered") : "Clustered";
    const isStacked = (si: number) => grouping !== "Clustered" && kindFor(si) === kind;
    const spans: Span[][] = data.series.map((s) => s.values.map((v) => (v === null ? null : { from: 0, to: v })));
    for (const onSecondary of [false, true]) {
      const members = data.series.map((_, i) => i).filter((i) => isStacked(i) && secondary.has(i) === onSecondary);
      const stacked = stackSpans(members.map((i) => data.series[i].values), grouping === "Percent", kind === "Column" || kind === "Bar");
      members.forEach((i, j) => (spans[i] = stacked[j]));
    }
    // The core has worked out where the bars of a waterfall float.
    const bars = kind === "Waterfall" ? data.waterfall : null;
    if (bars && data.series[0]) spans[0] = data.series[0].values.map((v, i) => (v === null ? null : bars[i]));
    const percentAxis = (onSecondary: boolean) => grouping === "Percent" && data.series.some((_, i) => isStacked(i) && secondary.has(i) === onSecondary);
    const valueFormat = axisFormat(data.look?.value_axis.format);
    const axisText = (v: number, onSecondary = false) =>
      !onSecondary && valueFormat ? valueFormat(v) : percentAxis(onSecondary) ? `${+(v * 100).toFixed(1)}%` : fmt(v);
    const axisValues = (onSecondary: boolean) =>
      spans.flatMap((s, i) => (secondary.has(i) === onSecondary ? s.flatMap((p) => (p ? [p.from, p.to] : [])) : []));
    const primaryValues = axisValues(false);
    const secondaryValues = axisValues(true);
    // The axes reach the ends of the error bars.
    const xEnds: number[] = [];
    for (const bar of data.error_bars ?? []) {
      data.series[bar.series]?.values.forEach((v, i) => {
        const span = spans[bar.series][i];
        if (v === null || !span) return;
        const e = errorEnds(bar, i, bar.x ? (data.x_values ? (data.x_values[i] ?? 0) : i + 1) : span.to);
        const into = bar.x ? xEnds : secondary.has(bar.series) ? secondaryValues : primaryValues;
        for (const end of [e.plus, e.minus]) if (end !== null) into.push(end);
      });
    }
    const stepFor = (span: number) => niceScale(0, span).step;
    const sc = fixedScale(niceScale(lowest(primaryValues, 0), highest(primaryValues, 0)), data.look?.value_axis, stepFor);
    const autoSecondary = niceScale(lowest(secondaryValues, 0), highest(secondaryValues, 0));
    const secondaryMin = props.secondaryAxisMin ?? autoSecondary.min;
    const secondaryMax = props.secondaryAxisMax ?? autoSecondary.max;
    // Fixed bounds get a step of their own; reusing the automatic step would
    // draw thousands of ticks when the bounds are far wider than the data.
    const secondaryScale = secondaryValues.length && secondaryMax > secondaryMin
      ? { min: secondaryMin, max: secondaryMax, step: niceScale(0, secondaryMax - secondaryMin).step }
      : null;
    const catTitle = props.categoryAxisTitle ?? "";
    const valTitle = props.valueAxisTitle ?? "";
    const [bottomTitle, leftTitle] = horizontal ? [valTitle, catTitle] : [catTitle, valTitle];
    const leftTitleW = leftTitle ? fs * 1.6 : 0;
    // The row fields of a pivot chart, one line each below the axis.
    const levels = horizontal ? null : axisLevels(data);
    const levelsH = levels ? (levels.length - 1) * fs * 1.5 : 0;
    const bottomTitleH = (bottomTitle ? fs * 1.6 : 0) + levelsH;
    const labelW = Math.max(...[sc.min, sc.max].map((v) => axisText(v).length)) * fs * 0.62 + 10 * z;
    const rightLabelW = secondaryScale ? Math.max(...[secondaryScale.min, secondaryScale.max].map((v) => axisText(v, true).length)) * fs * 0.62 + 10 * z : 0;
    const catLabelW = horizontal ? Math.min(W * 0.3, Math.max(20, ...data.categories.map((c) => c.length * fs * 0.75)) + 8 * z) : 0;
    const left = (horizontal ? catLabelW : labelW) + leftTitleW;
    // Half of the last value label hangs over the end of a horizontal value axis.
    const rightPad = horizontal ? Math.max(14 * z, axisText(sc.max).length * fs * 0.35) : 14 * z;
    const plot = { x: left, y: titleH, w: Math.max(10, W - left - rightLabelW - rightPad), h: Math.max(10, H - titleH - legendH - bottomTitleH - 24 * z) };
    if (bottomTitle) {
      out.push(
        <text key="bt" x={plot.x + plot.w / 2} y={plot.y + plot.h + 20 * z + fs * 1.1 + levelsH} textAnchor="middle" fontSize={fs} fill="#595959" fontFamily={FONT}>
          {bottomTitle}
        </text>,
      );
    }
    if (leftTitle) {
      const [tx, ty] = [fs * 1.2, plot.y + plot.h / 2];
      out.push(
        <text key="lt" x={tx} y={ty} transform={`rotate(-90 ${tx} ${ty})`} textAnchor="middle" fontSize={fs} fill="#595959" fontFamily={FONT}>
          {leftTitle}
        </text>,
      );
    }
    const n = Math.max(1, data.categories.length);
    const ticks: number[] = [];
    for (let v = sc.min; v <= sc.max + sc.step / 2; v += sc.step) ticks.push(v);
    const scatter = kind === "Scatter";
    const xs = scatter ? (data.x_values ?? data.categories.map((_, i) => i + 1)).map((v) => v ?? 0) : [];
    const xsc = scatter ? fixedScale(niceScale(lowest(xEnds, lowest(xs, Infinity)), highest(xEnds, highest(xs, -Infinity))), data.look?.x_axis, stepFor) : null;
    const xFormat = axisFormat(data.look?.x_axis.format) ?? fmt;
    const valuePos = (v: number, useSecondary = false) => {
      const scale = useSecondary && secondaryScale ? secondaryScale : sc;
      return horizontal ? plot.x + ((v - scale.min) / (scale.max - scale.min)) * plot.w : plot.y + plot.h - ((v - scale.min) / (scale.max - scale.min)) * plot.h;
    };
    // Gridlines and value labels.
    ticks.forEach((t, i) => {
      const p = valuePos(t);
      out.push(
        horizontal ? (
          <g key={`t${i}`}>
            <line x1={p} x2={p} y1={plot.y} y2={plot.y + plot.h} stroke="#D9D9D9" strokeWidth={z} />
            <text x={p} y={plot.y + plot.h + 14 * z} textAnchor="middle" fontSize={fs} fill="#595959" fontFamily={FONT}>
              {axisText(t)}
            </text>
          </g>
        ) : (
          <g key={`t${i}`}>
            <line x1={plot.x} x2={plot.x + plot.w} y1={p} y2={p} stroke="#D9D9D9" strokeWidth={z} />
            <text x={plot.x - 5 * z} y={p + fs * 0.35} textAnchor="end" fontSize={fs} fill="#595959" fontFamily={FONT}>
              {axisText(t)}
            </text>
          </g>
        ),
      );
    });
    // Bars start at the end of the axis nearest zero when it is outside.
    const zero = valuePos(Math.min(sc.max, Math.max(sc.min, 0)));
    const band = (horizontal ? plot.h : plot.w) / n;
    const catPos = (i: number) => (horizontal ? plot.y + band * (i + 0.5) : plot.x + band * (i + 0.5));
    const xPos = (v: number) => (xsc ? plot.x + ((v - xsc.min) / (xsc.max - xsc.min)) * plot.w : 0);
    // Category labels (thinned when crowded).
    if (!scatter) {
      // Bin labels are longer than the usual ones.
      const wide = kind === "Histogram" ? Math.max(2.6, data.categories.reduce((a, c) => Math.max(a, c.length), 0) * 0.55 + 0.6) : 2.6;
      const every = Math.max(1, Math.ceil((n * fs * wide) / (horizontal ? plot.h * 2.2 : plot.w)));
      if (levels) out.push(...levelNodes({ levels, x: plot.x, y: plot.y + plot.h, band, every, lineHeight: fs * 1.5, fontSize: fs, font: FONT, zoom: z }));
      else data.categories.forEach((c, i) => {
        if (i % every) return;
        out.push(
          horizontal ? (
            <text key={`c${i}`} x={plot.x - 5 * z} y={catPos(i) + fs * 0.35} textAnchor="end" fontSize={fs} fill="#595959" fontFamily={FONT}>
              {c}
            </text>
          ) : (
            <text key={`c${i}`} x={catPos(i)} y={plot.y + plot.h + 14 * z} textAnchor="middle" fontSize={fs} fill="#595959" fontFamily={FONT}>
              {c}
            </text>
          ),
        );
      });
    } else if (xsc) {
      for (let v = xsc.min; v <= xsc.max + xsc.step / 2; v += xsc.step) {
        out.push(
          <text key={`x${v}`} x={xPos(v)} y={plot.y + plot.h + 14 * z} textAnchor="middle" fontSize={fs} fill="#595959" fontFamily={FONT}>
            {xFormat(v)}
          </text>,
        );
      }
    }
    // Axis line.
    out.push(
      horizontal ? (
        <line key="axis" x1={zero} x2={zero} y1={plot.y} y2={plot.y + plot.h} stroke="#BFBFBF" strokeWidth={z} />
      ) : (
        <line key="axis" x1={plot.x} x2={plot.x + plot.w} y1={zero} y2={zero} stroke="#BFBFBF" strokeWidth={z} />
      ),
    );
    // Bars next to each other share the category's band; a stack takes one place.
    const isBar = (k: ChartKind) => k === "Column" || k === "Bar" || k === "Histogram" || k === "Waterfall";
    const slots = new Map<string, number>();
    const slotKey = (si: number) => (isStacked(si) ? `stack${secondary.has(si)}` : `s${si}`);
    data.series.forEach((_, si) => {
      const k = kindFor(si);
      if (isBar(k) && !slots.has(slotKey(si))) slots.set(slotKey(si), slots.size);
    });
    const ns = Math.max(1, slots.size);
    // From the end of each bar of a waterfall to the start of the next.
    bars?.slice(1).forEach((_, i) => {
      const y = valuePos(bars[i].to);
      out.push(<line key={`cn${i}`} className="waterfall-link" x1={catPos(i)} x2={catPos(i + 1)} y1={y} y2={y} stroke="#A6A6A6" strokeWidth={z} />);
    });
    if (secondaryScale && !horizontal) {
      const rightTicks: number[] = [];
      for (let v = secondaryScale.min; v <= secondaryScale.max + secondaryScale.step / 2; v += secondaryScale.step) rightTicks.push(v);
      rightTicks.forEach((tick, i) => {
        const p = valuePos(tick, true);
        out.push(<g key={`rt${i}`}><line x1={plot.x + plot.w} x2={plot.x + plot.w + 3 * z} y1={p} y2={p} stroke="#808080"/><text x={plot.x + plot.w + 5 * z} y={p + fs * 0.35} textAnchor="start" fontSize={fs} fill="#595959" fontFamily={FONT}>{axisText(tick, true)}</text></g>);
      });
    }
    // Fixed bounds can leave out part of the data; it is cut off at the plot.
    const clipped = !!data.look && [data.look.value_axis, scatter ? data.look.x_axis : {}].some((a) => a.min !== undefined || a.max !== undefined);
    const [firstDrawn, firstLabel] = [out.length, labels.length];
    // Error bars, drawn over every series.
    const errors: React.ReactNode[] = [];
    const errorBars = (si: number, across: (i: number) => number) => {
      for (const bar of data.error_bars ?? []) {
        if (bar.series !== si) continue;
        data.series[si].values.forEach((v, i) => {
          const span = spans[si][i];
          if (v === null || !span) return;
          // Along X (scatter only) the bar lies at the point's height.
          const e = errorEnds(bar, i, bar.x ? (xs[i] ?? 0) : span.to);
          const pos = (at: number) => (bar.x ? xPos(at) : valuePos(at, secondary.has(si)));
          const cross = bar.x ? valuePos(span.to, secondary.has(si)) : across(i);
          errors.push(errorBarNode(`e${si}-${bar.x}-${i}`, !bar.x && !horizontal, cross, pos(e.c), [e.plus, e.minus].map((end) => (end === null ? null : pos(end))), bar.cap, z));
        });
      }
    };
    data.series.forEach((s, si) => {
      const seriesKind = kindFor(si);
      const paint = seriesPaint(data, si, seriesKind);
      const color = paint.color;
      const useSecondary = secondary.has(si);
      const stacked = isStacked(si);
      const seriesValuePos = (v: number) => valuePos(v, useSecondary);
      if (isBar(seriesKind)) {
        // The bins of a histogram touch, told apart by a thin white edge.
        const histogram = seriesKind === "Histogram";
        const inner = histogram ? band : band * 0.62;
        const bw = inner / ns;
        const thick = bw * (histogram ? 1 : 0.92);
        errorBars(si, (i) => catPos(i) - inner / 2 + bw * slots.get(slotKey(si))! + thick / 2);
        s.values.forEach((v, i) => {
          if (v === null) return;
          const start = catPos(i) - inner / 2 + bw * slots.get(slotKey(si))!;
          const span = spans[si][i]!;
          const p = seriesValuePos(span.to);
          const seriesZero = seriesValuePos(span.from);
          const mid = start + thick / 2;
          const own = seriesPaint(data, si, seriesKind, i);
          const barColor = bars ? waterfallColor(fallColors, v, bars[i].total) : own.color;
          const outline = own.outline ? { stroke: own.outline, strokeWidth: (own.width ?? 1) * z } : {};
          if (stacked) {
            const c = (p + seriesZero) / 2;
            if (horizontal) label(`dl${si}-${i}`, c, mid + fs * 0.35, v, onColor(barColor));
            else label(`dl${si}-${i}`, mid, c + fs * 0.35, v, onColor(barColor));
          } else if (horizontal) label(`dl${si}-${i}`, p + (v < 0 ? -3 : 3) * z, mid + fs * 0.35, v, undefined, v < 0 ? "end" : "start");
          else label(`dl${si}-${i}`, mid, v < 0 ? p + fs : p - 3 * z, v);
          out.push(
            horizontal ? (
              <rect key={`b${si}-${i}`} x={Math.min(p, seriesZero)} y={start} width={Math.abs(p - seriesZero)} height={thick} fill={barColor} {...outline} />
            ) : (
              <rect key={`b${si}-${i}`} x={start} y={Math.min(p, seriesZero)} width={thick} height={Math.abs(p - seriesZero)} fill={barColor} stroke={histogram ? "#fff" : undefined} strokeWidth={histogram ? 0.75 * z : undefined} {...outline} />
            ),
          );
        });
      } else if (seriesKind === "Line" || seriesKind === "Area") {
        errorBars(si, catPos);
        const pts = spans[si].map((p, i) => (p === null ? null : [catPos(i), seriesValuePos(p.to)] as const));
        s.values.forEach((v, i) => {
          const span = spans[si][i];
          if (v === null || !span) return;
          if (seriesKind === "Line") label(`dl${si}-${i}`, catPos(i), seriesValuePos(span.to) - 5 * z, v);
          else label(`dl${si}-${i}`, catPos(i), (seriesValuePos(span.from) + seriesValuePos(span.to)) / 2 + fs * 0.35, v);
        });
        const segs: string[] = [];
        let cur = "";
        pts.forEach((p) => {
          if (!p) {
            if (cur) segs.push(cur);
            cur = "";
          } else cur += `${cur ? "L" : "M"}${p[0]},${p[1]}`;
        });
        if (cur) segs.push(cur);
        if (seriesKind === "Area") {
          const valid = pts.filter((p): p is readonly [number, number] => !!p);
          if (valid.length) {
            // Back along the zero line, or along the top of the area below.
            const base = spans[si].flatMap((p, i) => (p ? [[catPos(i), seriesValuePos(p.from)] as const] : [])).reverse();
            const d = `M${valid.map((p) => `${p[0]},${p[1]}`).join("L")}` + base.map((p) => `L${p[0]},${p[1]}`).join("") + "Z";
            out.push(<path key={`a${si}`} d={d} fill={color} opacity={0.85} />);
          }
        } else {
          segs.forEach((d, k) => out.push(<path key={`l${si}-${k}`} d={d} fill="none" stroke={color} strokeWidth={(paint.width ?? 2.25) * z} strokeLinejoin="round" />));
        }
      } else if (seriesKind === "Scatter" && scatter) {
        errorBars(si, (i) => xPos(xs[i] ?? 0));
        s.values.forEach((v, i) => {
          if (v === null) return;
          out.push(<circle key={`s${si}-${i}`} cx={xPos(xs[i] ?? 0)} cy={valuePos(v)} r={3.5 * z} fill={seriesPaint(data, si, seriesKind, i).color} />);
          label(`dl${si}-${i}`, xPos(xs[i] ?? 0), valuePos(v) - 6 * z, v);
        });
      }
      // 추세선 (선형): least squares over the points, as Excel draws it.
      // Excel has none for stacked series.
      if (props.trendline && !stacked && TRENDLINE_KINDS.includes(kind)) {
        const pts = s.values.map((v, i) => (v === null ? null : ([scatter ? (xs[i] ?? 0) : i + 1, v] as const))).filter((p): p is readonly [number, number] => !!p);
        if (pts.length >= 2) {
          const mx = pts.reduce((a, p) => a + p[0], 0) / pts.length;
          const my = pts.reduce((a, p) => a + p[1], 0) / pts.length;
          const sxx = pts.reduce((a, p) => a + (p[0] - mx) ** 2, 0);
          const slope = sxx ? pts.reduce((a, p) => a + (p[0] - mx) * (p[1] - my), 0) / sxx : 0;
          const at = (x: number) => my + slope * (x - mx);
          const x0 = scatter ? Math.min(...pts.map((p) => p[0])) : 1;
          const x1 = scatter ? Math.max(...pts.map((p) => p[0])) : n;
          const pos = (x: number) => (scatter ? xPos(x) : catPos(x - 1));
          const [a, b] = [x0, x1].map((x) => (horizontal ? [seriesValuePos(at(x)), pos(x)] : [pos(x), seriesValuePos(at(x))]));
          out.push(<line key={`tr${si}`} x1={a[0]} y1={a[1]} x2={b[0]} y2={b[1]} stroke={color} strokeWidth={1.5 * z} strokeDasharray={`${2 * z} ${2 * z}`} />);
        }
      }
    });
    out.push(...errors);
    if (clipped) {
      const drawn = out.splice(firstDrawn);
      out.push(
        <svg key="plot" className="chart-clip" x={plot.x} y={plot.y} width={plot.w} height={plot.h} viewBox={`${plot.x} ${plot.y} ${plot.w} ${plot.h}`} overflow="hidden">
          {drawn}
        </svg>,
      );
      // Labels of points that were cut off go too.
      const inside = labels.splice(firstLabel).filter((l) => {
        const { x, y } = (l as React.ReactElement<{ x: number; y: number }>).props;
        return x >= plot.x - fs && x <= plot.x + plot.w + fs && y >= plot.y - fs && y <= plot.y + plot.h + fs;
      });
      labels.push(...inside);
    }
  }

  out.push(...labels);

  // Legend.
  if (props.legend && items.length) {
    const sw = 9 * z;
    const widths = items.map((it) => sw + 4 * z + it.name.length * fs * 0.75 + 12 * z);
    const total = widths.reduce((a, b) => a + b, 0);
    let x = Math.max(4 * z, (W - total) / 2);
    const y = H - legendH / 2 - 2 * z;
    items.forEach((it, i) => {
      out.push(
        <g key={`lg${i}`}>
          <rect x={x} y={y - sw / 2} width={sw} height={sw} fill={it.color} stroke={it.border} />
          <text x={x + sw + 4 * z} y={y + fs * 0.35} fontSize={fs} fill="#595959" fontFamily={FONT}>
            {it.name}
          </text>
        </g>,
      );
      x += widths[i];
    });
  }

  return (
    <svg width={W} height={H} viewBox={`0 0 ${W} ${H}`} style={{ display: "block" }}>
      <rect x={0} y={0} width={W} height={H} fill="#fff" />
      {data.title && (
        <text x={W / 2} y={21 * z} textAnchor="middle" fontSize={14 * z} fill="#595959" fontFamily={FONT}>
          {data.title}
        </text>
      )}
      {note && (
        <text className="chart-note" x={8 * z} y={titleH - 9 * z} fontSize={fs} fill="#C55A11" fontFamily={FONT}>
          {`⚠ ${note}`}
        </text>
      )}
      {out}
    </svg>
  );
}

/** Charts of one sheet, placed over the cells. */
export function ChartLayer(props: {
  charts: Chart[];
  geo: OverlayGeometry;
  /** Bumped whenever cells change, to refetch chart data. */
  version: number;
  selected: number | null;
  onSelect(id: number | null): void;
  onChange(chart: Chart): void;
  onContextMenu(chart: Chart, x: number, y: number): void;
  onEdit(chart: Chart): void;
}) {
  const [data, setData] = useState<Record<number, ChartData>>({});
  const [live, setLive] = useState<Chart | null>(null);
  const drag = useRef<{ id: number; mode: string; x: number; y: number; start: Chart } | null>(null);
  const { geo } = props;
  const z = geo.zoom;

  useEffect(() => {
    let alive = true;
    Promise.all(props.charts.map((c) => api.chartData(c.id).then((d) => [c.id, d] as const).catch(() => null))).then((list) => {
      if (!alive) return;
      const next: Record<number, ChartData> = {};
      for (const e of list) if (e) next[e[0]] = e[1];
      setData(next);
    });
    return () => {
      alive = false;
    };
  }, [props.charts, props.version]);

  useEffect(() => {
    const move = (e: MouseEvent) => {
      const d = drag.current;
      if (!d) return;
      const dx = (e.clientX - d.x) / z;
      const dy = (e.clientY - d.y) / z;
      const a = { ...d.start.anchor };
      if (d.mode === "move") {
        a.dx += dx;
        a.dy += dy;
      } else {
        if (d.mode.includes("e")) a.width = Math.max(80, a.width + dx);
        if (d.mode.includes("s")) a.height = Math.max(60, a.height + dy);
        if (d.mode.includes("w")) {
          const w = Math.max(80, a.width - dx);
          a.dx += a.width - w;
          a.width = w;
        }
        if (d.mode.includes("n")) {
          const h = Math.max(60, a.height - dy);
          a.dy += a.height - h;
          a.height = h;
        }
      }
      setLive({ ...d.start, anchor: a });
    };
    const up = () => {
      const d = drag.current;
      drag.current = null;
      setLive((cur) => {
        if (d && cur && JSON.stringify(cur.anchor) !== JSON.stringify(d.start.anchor)) props.onChange(normalizeAnchor(cur, geo));
        return null;
      });
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
    return () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
    };
  });

  const begin = (c: Chart, mode: string, e: React.MouseEvent) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    e.preventDefault();
    props.onSelect(c.id);
    drag.current = { id: c.id, mode, x: e.clientX, y: e.clientY, start: c };
  };

  return (
    <>
      {props.charts.map((c0) => {
        const c = live && live.id === c0.id ? live : c0;
        const base = geo.cellRect(c.anchor.row, c.anchor.col);
        const x = base.x + c.anchor.dx * z;
        const y = base.y + c.anchor.dy * z;
        const w = c.anchor.width * z;
        const h = c.anchor.height * z;
        if (x > geo.width || y > geo.height || x + w < 0 || y + h < 0) return null;
        const d = data[c.id];
        const sel = props.selected === c.id;
        return (
          <div
            key={c.id}
            className={`chart-box ${sel ? "selected" : ""}`}
            style={{ left: x, top: y, width: w, height: h }}
            onMouseDown={(e) => begin(c0, "move", e)}
            onDoubleClick={() => props.onEdit(c0)}
            onWheel={(e) => {
              // Scrolling over a chart scrolls the sheet, as in Excel.
              document.querySelector(".grid-scroll")?.dispatchEvent(new WheelEvent("wheel", e.nativeEvent));
            }}
            onContextMenu={(e) => {
              e.preventDefault();
              e.stopPropagation();
              props.onSelect(c0.id);
              props.onContextMenu(c0, e.clientX, e.clientY);
            }}
          >
            {d ? (
              <ChartSvg {...chartSettings(c)} data={d} width={w} height={h} zoom={z} />
            ) : (
              <div className="chart-empty">{tr("데이터 없음")}</div>
            )}
            {sel &&
              ["nw", "n", "ne", "e", "se", "s", "sw", "w"].map((m) => (
                <span key={m} className={`chart-handle h-${m}`} onMouseDown={(e) => begin(c0, m, e)} />
              ))}
          </div>
        );
      })}
    </>
  );
}

/** After a move, re-anchor the chart to the cell under its top-left corner (Excel's model). */
export function normalizeAnchor<T extends { anchor: Chart["anchor"] }>(c: T, geo: OverlayGeometry): T {
  const a = { ...c.anchor };
  const z = geo.zoom;
  // Walk left/up when the offset went negative, right/down while it exceeds the cell.
  let guard = 0;
  while (a.dx < 0 && a.col > 1 && guard++ < 2000) {
    a.col -= 1;
    a.dx += geo.cellRect(a.row, a.col).w / z;
  }
  while (a.dy < 0 && a.row > 1 && guard++ < 4000) {
    a.row -= 1;
    a.dy += geo.cellRect(a.row, a.col).h / z;
  }
  for (;;) {
    const cw = geo.cellRect(a.row, a.col).w / z;
    if (cw <= 0 || a.dx < cw || guard++ > 6000) break;
    a.dx -= cw;
    a.col += 1;
  }
  for (;;) {
    const ch = geo.cellRect(a.row, a.col).h / z;
    if (ch <= 0 || a.dy < ch || guard++ > 8000) break;
    a.dy -= ch;
    a.row += 1;
  }
  a.dx = Math.max(0, a.dx);
  a.dy = Math.max(0, a.dy);
  return { ...c, anchor: a };
}
