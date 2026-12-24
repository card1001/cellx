// Formatting an xlsx file gave a chart, as far as CellX draws it: colors of
// series and points, bounds and number formats of the axes.
import type { ChartData, ChartKind, ChartLook, SeriesLook } from "./api";

export { fixedScale } from "./chartScale";

/** Office theme accent colors, Excel's default series colors. */
export const SERIES_COLORS = ["#4472C4", "#ED7D31", "#A5A5A5", "#FFC000", "#5B9BD5", "#70AD47", "#264478", "#9E480E"];

export interface Paint {
  color: string;
  /** Outline of a filled shape. */
  outline?: string;
  /** Of the outline, or of the series line; in pixels. */
  width?: number;
  /** Of that line, as the file format names it. */
  dash?: string;
}

const LINES: ChartKind[] = ["Line", "Radar"];

function paintOf(look: SeriesLook | null | undefined, kind: ChartKind, automatic: string): Paint {
  if (!look) return { color: automatic };
  if (LINES.includes(kind)) return { color: look.line ?? automatic, width: look.line_width, dash: look.dash };
  if (kind === "Scatter") {
    // Only the points of a scatter chart are drawn: a file with lines alone still shows them.
    const seen = [look.marker, look.line].find((c) => c && c !== "none");
    return { color: seen ?? automatic };
  }
  const outline = look.line && look.line !== "none" ? look.line : undefined;
  return { color: look.fill ?? automatic, outline, width: outline ? look.line_width : undefined, dash: outline ? look.dash : undefined };
}

/** The colors of a series, or of one of its points. Pies color every point. */
export function seriesPaint(data: ChartData, series: number, kind: ChartKind, point?: number): Paint {
  const look = data.look?.series[series];
  const pie = kind === "Pie" || kind === "Doughnut";
  const automatic = SERIES_COLORS[(pie ? (point ?? 0) : series) % SERIES_COLORS.length];
  // The slices of a pie do not take the color of their series unless the file says so.
  const whole = paintOf(look, kind, automatic);
  const own = point === undefined ? undefined : look?.points?.[point];
  if (!own) return whole;
  const p = paintOf(own, kind, whole.color);
  return { color: p.color, outline: p.outline ?? whole.outline, width: p.width ?? whole.width, dash: p.dash ?? whole.dash };
}

/** The marker of a point; null without one. Scatter charts always have markers. */
export function seriesMarker(data: ChartData, series: number, kind: ChartKind, point: number): { symbol: string; size: number; color: string } | null {
  const look = data.look?.series[series];
  const own = look?.points?.[point];
  const scatter = kind === "Scatter";
  const symbol = own?.symbol ?? (own?.marker === "none" ? undefined : look?.symbol);
  if (!symbol && !scatter) return null;
  const fill = [own?.marker, look?.marker].find((c) => c && c !== "none");
  const color = scatter ? seriesPaint(data, series, kind, point).color : (fill ?? seriesPaint(data, series, kind, point).color);
  return { symbol: symbol ?? "circle", size: own?.size ?? look?.size ?? 5, color };
}

/** The look of the series and points left after hiding some. */
export function visibleLook(look: ChartLook | null | undefined, series: number[], hiddenPoints: Set<number>): ChartLook | null | undefined {
  if (!look) return look;
  const shift = (i: number) => i - [...hiddenPoints].filter((h) => h < i).length;
  return {
    ...look,
    series: series.map((i) => {
      const s = look.series[i];
      if (!s?.points) return s ?? null;
      const kept = Object.entries(s.points).filter(([p]) => !hiddenPoints.has(Number(p)));
      return { ...s, points: Object.fromEntries(kept.map(([p, v]) => [shift(Number(p)), v])) };
    }),
  };
}

/** Formats axis numbers with a simple number format; null: one CellX does not
 *  draw on an axis (dates, fractions, exponents, conditions). */
export function axisFormat(code: string | undefined | null): ((v: number) => string) | null {
  if (!code) return null;
  const sections = splitSections(code).map(readSection);
  if (sections.some((s) => !s)) return null;
  const [positive, negative, zero] = sections as Section[];
  return (v) => {
    const s = v < 0 && negative ? negative : v === 0 && zero ? zero : positive;
    const sign = v < 0 && !negative ? "-" : "";
    if (s.digits === null) return s.before;
    const n = (Math.abs(v) * (s.percent ? 100 : 1)) / 1000 ** s.thousands;
    const text = n.toLocaleString("en-US", { minimumFractionDigits: s.min, maximumFractionDigits: s.digits, useGrouping: s.group });
    return `${/[1-9]/.test(text) ? sign : ""}${s.before}${text}${s.after}`;
  };
}

interface Section {
  before: string;
  after: string;
  /** Most decimals; null: text only. */
  digits: number | null;
  min: number;
  group: boolean;
  percent: boolean;
  /** Trailing commas, each dividing by a thousand. */
  thousands: number;
}

function splitSections(code: string): string[] {
  const out = [""];
  let quoted = false;
  for (let i = 0; i < code.length; i++) {
    const c = code[i];
    if (c === "\\" && !quoted) {
      out[out.length - 1] += c + (code[++i] ?? "");
      continue;
    }
    if (c === '"') quoted = !quoted;
    if (c === ";" && !quoted) out.push("");
    else out[out.length - 1] += c;
  }
  return out;
}

function readSection(code: string): Section | null {
  const s: Section = { before: "", after: "", digits: null, min: 0, group: false, percent: false, thousands: 0 };
  let digits = "";
  let ended = false;
  const literal = (t: string) => {
    if (digits) {
      ended = true;
      s.after += t;
    } else s.before += t;
  };
  for (let i = 0; i < code.length; i++) {
    const c = code[i];
    if (c === '"') {
      const end = code.indexOf('"', i + 1);
      if (end < 0) return null;
      literal(code.slice(i + 1, end));
      i = end;
    } else if (c === "\\") literal(code[++i] ?? "");
    else if (c === "_") {
      literal(" ");
      i++;
    } else if (c === "*") i++;
    else if (c === "[") {
      const end = code.indexOf("]", i);
      const inside = code.slice(i + 1, end);
      if (end < 0 || /^[<>=]/.test(inside) || /^(h+|m+|s+)$/i.test(inside)) return null;
      // `[$₩-412]` is a currency; `[Red]` a color, which axes ignore.
      if (inside.startsWith("$")) literal(inside.slice(1).split("-")[0]);
      i = end;
    } else if ("0#.,".includes(c)) {
      if (ended) return null;
      digits += c;
    } else if (c === "%") {
      s.percent = true;
      literal("%");
    } else if (/[A-Za-z?/@]/.test(c)) return null;
    else literal(c);
  }
  if (!digits) return code.trim() || s.before ? s : { ...s, before: "" };
  const tail = /,+$/.exec(digits);
  if (tail) {
    s.thousands = tail[0].length;
    digits = digits.slice(0, -tail[0].length);
  }
  const [whole, fraction = "", more] = digits.split(".");
  // Leading zeros (`000`) are not drawn.
  if (more !== undefined || fraction.includes(",") || (whole.match(/0/g)?.length ?? 0) > 1) return null;
  s.group = whole.includes(",");
  s.digits = Math.min(20, fraction.length);
  s.min = Math.min(20, fraction.lastIndexOf("0") + 1);
  return s;
}
