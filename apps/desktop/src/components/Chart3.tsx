// Stock, funnel and treemap charts: the drawing of Chart.tsx's ChartSvg for them.
import type { ChartData, ChartKind, TreeNode } from "../api";
import { tr } from "../i18n";
import { niceScale } from "./Chart";
import { textStyle, type LabelSpot } from "./ChartText";
import { axisFormat, fixedScale, seriesPaint } from "../chartLook";
import { gridLine, MAJOR_GRID, MINOR_GRID, minorTicksOf, ticksOf } from "../chartScale";

export interface NodeProps {
  data: ChartData;
  /** The area to draw in. */
  box: { x: number; y: number; w: number; h: number };
  zoom: number;
  fontSize: number;
  font: string;
  fmt(v: number): string;
  label(key: string, x: number, y: number, v: number, fill?: string, anchor?: "start" | "middle" | "end", spot?: LabelSpot): void;
  plotNode(box: { x: number; y: number; w: number; h: number }): React.ReactNode;
}

/** The value series a stock chart takes (as the core's). */
export function stockSeries(kind: ChartKind): number | null {
  return kind === "StockHlc" ? 3 : kind === "StockOhlc" || kind === "StockVhlc" ? 4 : kind === "StockVohlc" ? 5 : null;
}

export const hasVolume = (kind: ChartKind) => kind === "StockVhlc" || kind === "StockVohlc";
const hasOpen = (kind: ChartKind) => kind === "StockOhlc" || kind === "StockVohlc";

export const UP_FILL = "#fff";
export const DOWN_FILL = "#404040";

/** What the core tells about the data of a chart. */
export function noteText(note: string | null | undefined): string | null {
  if (note === "stock_count") return tr("값 열의 수가 주식형 차트와 맞지 않아 꺾은선으로 그립니다.");
  if (note === "stock_order") return tr("고가보다 크거나 저가보다 작은 값이 있습니다. 열 순서를 확인하세요.");
  if (note === "negative") return tr("음수 값은 그리지 않습니다.");
  return null;
}

/** Prices far from zero do not start at zero (Excel's rule for a value axis). */
export function priceScale(lo: number, hi: number): { min: number; max: number; step: number } {
  if (!(lo > 0 && lo > (hi * 5) / 6)) return niceScale(lo, hi);
  const base = lo - (hi - lo) / 2;
  const step = niceScale(0, hi - base || Math.abs(hi) / 10).step;
  const min = Math.floor(base / step) * step;
  return { min, max: Math.max(min + step, Math.ceil(hi / step) * step), step };
}

export function stockNodes(p: NodeProps & { kind: ChartKind }): React.ReactNode[] {
  const { data, box, zoom: z, fontSize: fs, kind } = p;
  const [valueText, catText] = [textStyle(data.look?.value_axis.text, z), textStyle(data.look?.x_axis.text, z)];
  const volume = hasVolume(kind) ? data.series[0] : null;
  const prices = data.series.slice(volume ? 1 : 0);
  const open = hasOpen(kind) ? prices[0] : null;
  const close = prices[prices.length - 1];
  const all = prices.flatMap((s) => s.values).filter((v): v is number => v !== null);
  const [lo, hi] = all.reduce(([a, b], v) => [Math.min(a, v), Math.max(b, v)], [Infinity, -Infinity]);
  let priceAxis = all.length ? priceScale(lo, hi) : niceScale(0, 1);
  const volumes = (volume?.values ?? []).map((v) => v ?? 0);
  let volumeAxis = niceScale(volumes.reduce((a, v) => Math.min(a, v), 0), volumes.reduce((a, v) => Math.max(a, v), 0));
  // The file's bounds are those of its first axis.
  const stepFor = (span: number) => niceScale(0, span).step;
  if (volume) volumeAxis = fixedScale(volumeAxis, data.look?.value_axis, stepFor);
  else priceAxis = fixedScale(priceAxis, data.look?.value_axis, stepFor);
  const [look, xLook] = [data.look?.value_axis, data.look?.x_axis];
  // The first axis alone has the formatting.
  const first = (v: number) => (axisFormat(look?.format) ?? p.fmt)(v);
  const width = (s: typeof priceAxis) => {
    const [fmt, off] = s === (volume ? volumeAxis : priceAxis) ? [first, look?.hidden] : [p.fmt, false];
    return off ? 14 * z : Math.max(...(look ? ticksOf(s) : [s.min, s.max]).map((v) => fmt(v).length)) * (fmt === first ? valueText.fontSize : fs) * 0.62 + 10 * z;
  };
  const [major, minor] = [gridLine(look?.major_grid, true, MAJOR_GRID, z), gridLine(look?.minor_grid, false, MINOR_GRID, z)];
  const leftW = width(volume ? volumeAxis : priceAxis);
  const rightW = volume ? width(priceAxis) : 14 * z;
  const plot = { x: box.x + leftW, y: box.y + 6 * z, w: Math.max(10, box.w - leftW - rightW), h: Math.max(10, box.h - (19 * z + catText.fontSize)) };
  const place = (s: typeof priceAxis) => (v: number) =>
    plot.y + plot.h - ((Math.min(s.max, Math.max(s.min, v)) - s.min) / (s.max - s.min)) * plot.h;
  const [py, vy] = [place(priceAxis), place(volumeAxis)];
  const out: React.ReactNode[] = [p.plotNode(plot)];
  const axis = (s: typeof priceAxis, key: string, x: number, anchor: "start" | "end", pos: (v: number) => number, grid: boolean) => {
    if (grid && minor) minorTicksOf(s).forEach((t, i) => out.push(<line key={`mg${i}`} x1={plot.x} x2={plot.x + plot.w} y1={pos(t)} y2={pos(t)} {...minor} data-part="grid:value:minor" />));
    for (let i = 0; i <= 100 && s.min + i * s.step <= s.max + s.step / 2; i++) {
      const t = s.min + i * s.step;
      if (grid && major) out.push(<line key={`g${i}`} x1={plot.x} x2={plot.x + plot.w} y1={pos(t)} y2={pos(t)} {...major} data-part="grid:value:major" />);
      if (grid && look?.hidden) continue;
      out.push(<text key={`${key}${i}`} x={x} y={pos(t) + fs * 0.35} textAnchor={anchor} {...(grid ? valueText : textStyle(undefined, z))} data-part={grid ? "axis:value" : undefined}>{(grid ? first : p.fmt)(t)}</text>);
    }
  };
  if (volume) {
    axis(volumeAxis, "v", plot.x - 5 * z, "end", vy, true);
    axis(priceAxis, "p", plot.x + plot.w + 5 * z, "start", py, false);
  } else axis(priceAxis, "p", plot.x - 5 * z, "end", py, true);
  const n = Math.max(1, data.categories.length);
  const band = plot.w / n;
  const at = (i: number) => plot.x + band * (i + 0.5);
  const longest = data.categories.reduce((a, c) => Math.max(a, c.length), 0);
  const every = Math.max(1, Math.ceil((n * catText.fontSize * Math.max(2.6, longest * 0.6 + 0.6)) / plot.w));
  data.categories.forEach((c, i) => {
    if (i % every === 0 && !xLook?.hidden) out.push(<text key={`c${i}`} x={at(i)} y={plot.y + plot.h + (3 * z + catText.fontSize)} textAnchor="middle" {...catText} data-part="axis:category">{c}</text>);
  });
  const xMajor = gridLine(xLook?.major_grid, false, MAJOR_GRID, z);
  if (xMajor) for (let i = 0; i <= Math.min(n, 500); i++) out.push(<line key={`xg${i}`} x1={plot.x + band * i} x2={plot.x + band * i} y1={plot.y} y2={plot.y + plot.h} {...xMajor} data-part="grid:category:major" />);
  if (!xLook?.hidden) out.push(<line key="axis" x1={plot.x} x2={plot.x + plot.w} y1={plot.y + plot.h} y2={plot.y + plot.h} stroke="#BFBFBF" strokeWidth={z} data-part="axis:category" />);
  if (volume) {
    const fill = seriesPaint(data, 0, "Column").color;
    volume.values.forEach((v, i) => {
      if (v === null) return;
      out.push(<rect key={`vol${i}`} className="stock-volume" x={at(i) - band * 0.3} y={Math.min(vy(v), vy(0))} width={band * 0.6} height={Math.abs(vy(v) - vy(0))} fill={fill} />);
      p.label(`dlv${i}`, at(i), vy(v) - 3 * z, v);
    });
  }
  for (let i = 0; i < data.categories.length; i++) {
    const values = prices.map((s) => s.values[i] ?? null).filter((v): v is number => v !== null);
    if (!values.length) continue;
    const x = at(i);
    const [a, b] = values.reduce(([a, b], v) => [Math.min(a, v), Math.max(b, v)], [Infinity, -Infinity]);
    out.push(<line key={`hl${i}`} className="stock-high-low" x1={x} x2={x} y1={py(b)} y2={py(a)} stroke="#404040" strokeWidth={z} />);
    const c = close?.values[i] ?? null;
    const o = open?.values[i] ?? null;
    if (open && o !== null && c !== null) {
      const up = c >= o;
      out.push(<rect key={`ud${i}`} className={up ? "stock-up" : "stock-down"} x={x - band * 0.2} y={Math.min(py(o), py(c))} width={band * 0.4} height={Math.max(z, Math.abs(py(o) - py(c)))} fill={up ? UP_FILL : DOWN_FILL} stroke="#404040" strokeWidth={z} />);
    } else if (!open && c !== null) {
      out.push(<line key={`cl${i}`} className="stock-close" x1={x} x2={x + Math.min(band * 0.3, 7 * z)} y1={py(c)} y2={py(c)} stroke="#404040" strokeWidth={2 * z} />);
    }
    prices.forEach((s, k) => {
      const v = s.values[i];
      if (v !== null && v !== undefined) p.label(`dl${k}-${i}`, x + Math.min(band * 0.25, 8 * z), py(v) + fs * 0.35, v, undefined, "start");
    });
  }
  return out;
}

/** Centred bars, the first category on top, as wide as their values. */
export function funnelNodes(p: NodeProps): React.ReactNode[] {
  const { data, box, zoom: z, fontSize: fs, font } = p;
  const s = data.series[0];
  if (!s) return [];
  const n = Math.max(1, data.categories.length);
  const longest = data.categories.reduce((a, c) => Math.max(a, textWidth(c, fs)), 0);
  const left = Math.min(box.w * 0.3, longest + 8 * z);
  const plot = { x: box.x + left + 4 * z, y: box.y + 4 * z, w: Math.max(10, box.w - left - 16 * z), h: Math.max(10, box.h - 10 * z) };
  const max = s.values.reduce<number>((a, v) => Math.max(a, v ?? 0), 0);
  const band = plot.h / n;
  const every = Math.max(1, Math.ceil((fs * 1.2) / band));
  const { color } = seriesPaint(data, 0, "Bar");
  const out: React.ReactNode[] = [];
  data.categories.forEach((c, i) => {
    const mid = plot.y + band * (i + 0.5);
    if (i % every === 0) out.push(<text key={`c${i}`} x={plot.x - 6 * z} y={mid + fs * 0.35} textAnchor="end" fontSize={fs} fill="#595959" fontFamily={font}>{fitText(c, left, fs) ?? ""}</text>);
    const v = s.values[i];
    if (v === null || v === undefined || v < 0) return;
    const w = max > 0 ? (v / max) * plot.w : 0;
    out.push(<rect key={`f${i}`} className="funnel-bar" x={plot.x + (plot.w - w) / 2} y={mid - band * 0.45} width={w} height={band * 0.9} fill={seriesPaint(data, 0, "Bar", i).color ?? color} />);
    const inside = w > textWidth(p.fmt(v), fs) + 6 * z;
    p.label(`dl${i}`, plot.x + plot.w / 2, mid + fs * 0.35, v, inside ? "#fff" : "#262626");
  });
  return out;
}

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** Squarified layout (Bruls, Huizing, van Wijk): rectangles of `box` with areas
 *  in proportion to `values`, which are positive and largest first. */
export function squarify(values: number[], box: Rect): Rect[] {
  const total = values.reduce((a, v) => a + v, 0);
  const out: Rect[] = [];
  if (!(total > 0) || box.w <= 0 || box.h <= 0) return values.map(() => ({ x: box.x, y: box.y, w: 0, h: 0 }));
  const scale = (box.w * box.h) / total;
  let { x, y, w, h } = box;
  let i = 0;
  while (i < values.length) {
    const side = Math.min(w, h);
    // The worst aspect ratio of a row of this sum along the short side.
    const worst = (sum: number, big: number, small: number) => Math.max((side * side * big) / (sum * sum), (sum * sum) / (side * side * small));
    const first = values[i] * scale;
    let sum = first;
    let end = i + 1;
    while (end < values.length) {
      const area = values[end] * scale;
      if (worst(sum + area, first, area) > worst(sum, first, values[end - 1] * scale)) break;
      sum += area;
      end++;
    }
    const thick = side > 0 ? sum / side : 0;
    const column = w >= h;
    let along = column ? y : x;
    for (; i < end; i++) {
      const length = thick > 0 ? (values[i] * scale) / thick : 0;
      out.push(column ? { x, y: along, w: thick, h: length } : { x: along, y, w: length, h: thick });
      along += length;
    }
    if (column) {
      x += thick;
      w = Math.max(0, w - thick);
    } else {
      y += thick;
      h = Math.max(0, h - thick);
    }
  }
  return out;
}

/** Wide (East Asian) characters take a whole em, others a little over half. */
export const textWidth = (text: string, fs: number) => [...text].reduce((a, c) => a + (c.codePointAt(0)! >= 0x2e80 ? 1 : 0.6) * fs, 0);

/** The text, or its start with …, that fits `width`; null when nothing useful does. */
export function fitText(text: string, width: number, fs: number): string | null {
  if (textWidth(text, fs) <= width) return text;
  const chars = [...text];
  while (chars.length > 1) {
    chars.pop();
    if (textWidth(`${chars.join("")}…`, fs) <= width) return `${chars.join("")}…`;
  }
  return null;
}

const GROUP_COLORS = ["#4472C4", "#ED7D31", "#A5A5A5", "#FFC000", "#5B9BD5", "#70AD47", "#264478", "#9E480E", "#636363", "#997300", "#255E91", "#43682B"];
export const groupColor = (i: number) => GROUP_COLORS[i % GROUP_COLORS.length];

export const nodeName = (node: TreeNode) => (node.others ? `${tr("기타")} (${node.others})` : node.label || tr("(비어 있음)"));

export function treemapNodes(p: NodeProps & { dataLabels: boolean }): React.ReactNode[] {
  const { data, box, zoom: z, fontSize: fs, font } = p;
  const out: React.ReactNode[] = [];
  const names: React.ReactNode[] = [];
  const text = (key: string, value: string, x: number, y: number, fill: string, bold = false) =>
    names.push(<text key={key} className="treemap-label" x={x} y={y} fontSize={fs} fill={fill} fontWeight={bold ? "bold" : undefined} fontFamily={font}>{value}</text>);
  const draw = (nodes: TreeNode[], area: Rect, path: string, top: number | null) => {
    squarify(nodes.map((n) => n.value), area).forEach((r, i) => {
      // Under half a pixel there is nothing to see, nor in what is inside.
      if (r.w < 0.5 || r.h < 0.5) return;
      const node = nodes[i];
      const key = `${path}-${i}`;
      const color = groupColor(top ?? i);
      const ink = color === "#A5A5A5" || color === "#FFC000" ? "#262626" : "#fff";
      const pad = 3 * z;
      if (node.children?.length) {
        // A band with the name over the group, where it has the room.
        const band = r.h > fs * 3 && r.w > fs * 2 ? fs * 1.4 : 0;
        const name = band ? fitText(nodeName(node), r.w - 2 * pad, fs) : null;
        out.push(<rect key={key} className="treemap-group" x={r.x} y={r.y} width={r.w} height={r.h} fill={color} stroke="#fff" strokeWidth={2 * z} />);
        if (name) text(`t${key}`, name, r.x + pad, r.y + fs * 1.05, ink, true);
        draw(node.children, { x: r.x, y: r.y + (name ? band : 0), w: r.w, h: r.h - (name ? band : 0) }, key, top ?? i);
        return;
      }
      out.push(<rect key={key} className="treemap-leaf" x={r.x} y={r.y} width={r.w} height={r.h} fill={color} stroke="#fff" strokeWidth={z} />);
      if (r.h < fs * 1.3) return;
      const name = fitText(nodeName(node), r.w - 2 * pad, fs);
      if (name) text(`t${key}`, name, r.x + pad, r.y + fs * 1.1, ink);
      const value = p.fmt(node.value);
      if (p.dataLabels && name && r.h >= fs * 2.5 && textWidth(value, fs) <= r.w - 2 * pad) text(`v${key}`, value, r.x + pad, r.y + fs * 2.3, ink);
    });
  };
  draw(data.tree ?? [], { x: box.x + 8 * z, y: box.y, w: Math.max(0, box.w - 16 * z), h: Math.max(0, box.h - 6 * z) }, "n", null);
  return [...out, ...names];
}
