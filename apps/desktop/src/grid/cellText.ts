/** Where the text of a cell goes when its format is more than a side and a
 * height: rotated, stacked, indented, shrunk, repeated, justified or
 * distributed text, underline kinds, superscript and subscript. The grid draws
 * the result on its canvas and printing draws it as SVG. */
import type { CellStyle } from "../api";

export type Measure = (text: string) => number;

export interface TextPiece {
  t: string;
  x: number;
  /** The baseline. */
  y: number;
}

export interface TextLayout {
  /** Turn by this many radians (clockwise) around (`cx`, `cy`); the pieces are
   * placed from there. */
  angle: number;
  cx: number;
  cy: number;
  /** The font's height in pixels after shrinking and for super/subscript. */
  px: number;
  pieces: TextPiece[];
  /** Underlines and strikethroughs. */
  rules: { x: number; y: number; w: number; h: number }[];
  /** The horizontal room the text takes in the cell. */
  x0: number;
  x1: number;
  /** Text too long for the cell may go on over empty cells beside it. */
  spills: "left" | "right" | "center" | null;
}

export interface TextInput {
  text: string;
  style: CellStyle;
  w: number;
  h: number;
  /** The font's height in pixels, zoomed. */
  px: number;
  z: number;
  /** The width of one indent step (three spaces of the default font). */
  indent: number;
  numeric?: boolean;
  error?: boolean;
  merged?: boolean;
  /** The width of a text in the cell's font at `px`. */
  measure: Measure;
  /** A General number fitted to a width; null when it does not fit. */
  fit?: (room: number, measure: Measure) => string | null;
}

export const STACKED = 255;
const SCRIPT = 0.65;

/** Whether the plain drawing of the grid is not enough. */
export function needsLayout(st: CellStyle | undefined): boolean {
  if (!st) return false;
  return !!(
    st.rotation ||
    st.indent ||
    st.shrink ||
    st.vert_align ||
    st.underline_kind ||
    st.reading_order === 2 ||
    (st.underline && st.strike) ||
    (st.align && st.align !== "left" && st.align !== "right" && st.align !== "center") ||
    st.valign === "justify" ||
    st.valign === "distributed"
  );
}

/** Degrees counterclockwise, from the file's 0 to 180. */
export const degreesOf = (rotation: number): number => (rotation > 90 ? 90 - rotation : rotation);

export function wrapLines(measure: Measure, text: string, width: number): string[] {
  const out: string[] = [];
  for (const para of text.split("\n")) {
    let line = "";
    for (const ch of para) {
      if (line && measure(line + ch) > width) {
        // Prefer breaking at the last space, like Excel.
        const sp = line.lastIndexOf(" ");
        if (sp > 0 && ch !== " ") {
          out.push(line.slice(0, sp));
          line = line.slice(sp + 1) + ch;
        } else {
          out.push(line);
          line = ch === " " ? "" : ch;
        }
      } else line += ch;
    }
    out.push(line);
  }
  return out;
}

const WIDE = /[\u1100-\u11ff\u2e80-\u9fff\uac00-\ud7af\uf900-\ufaff\uff00-\uffef]/;

/** The parts a justified line is pulled apart into. */
export function justifiedParts(line: string, distributed: boolean): string[] {
  const words = line.split(" ").filter(Boolean);
  // Without spaces only East Asian letters spread, and only when distributed.
  return words.length < 2 && distributed && WIDE.test(line) ? [...line] : words;
}

export function layoutCellText(p: TextInput): TextLayout {
  const { style: st, w, h, z } = p;
  const pad = 3 * z;
  const rotation = st.rotation ?? 0;
  const rtl = st.reading_order === 2;
  const align = st.align ?? (p.numeric ? "right" : p.error ? "center" : rtl ? "right" : rotation === STACKED ? "center" : "left");
  const valign = st.valign ?? "bottom";
  const spread = align === "justify" || align === "distributed";
  const script = st.vert_align ? SCRIPT : 1;
  let px = p.px * script;
  let measure: Measure = (t) => p.measure(t) * script;
  const left = pad + (align === "left" || align === "distributed" ? p.indent * (st.indent ?? 0) : 0);
  const right = pad + (align === "right" || align === "distributed" ? p.indent * (st.indent ?? 0) : 0);
  const room = Math.max(1, w - left - right);
  const angled = rotation !== 0 && rotation !== STACKED;
  const degrees = angled ? degreesOf(rotation) : 0;
  const upright = Math.abs(degrees) === 90;
  const wraps = rotation !== STACKED && (!!st.wrap || spread || valign === "justify" || valign === "distributed");
  const wrapWidth = !angled ? room : upright ? h - 2 * pad : Infinity;

  let text = p.text;
  if (rotation === 0 && !wraps && !p.merged) {
    const fitted = p.fit?.(room, measure);
    if (fitted !== null && fitted !== undefined) text = fitted;
  }
  let lines = rotation === STACKED ? text.split("\n") : wraps ? wrapLines(measure, text, wrapWidth) : [angled ? text : text.replace(/\n/g, "")];
  const widest = () => Math.max(0, ...lines.map((l) => measure(l)));
  let spills: TextLayout["spills"] = null;

  if (st.shrink && !wraps && rotation !== STACKED) {
    const long = widest();
    const limit = upright ? h - 2 * pad : room;
    if (long > limit && !(angled && !upright)) {
      const k = Math.max(limit / long, 1 / px);
      const full = measure;
      measure = (t) => full(t) * k;
      px *= k;
    }
  }
  if (align === "fill" && rotation === 0 && !wraps) {
    const one = measure(text);
    if (one > 0) lines = [text.repeat(Math.max(1, Math.floor(room / one)))];
  } else if (rotation === 0 && !wraps && !p.merged && widest() > room + 0.01) {
    // Numbers never spill: Excel shows #### when they do not fit.
    if (p.numeric) lines = ["#".repeat(Math.max(1, Math.floor(room / (measure("#") || 1))))];
    else spills = align === "right" ? "right" : align === "center" || align === "centerContinuous" ? "center" : "left";
  }

  const full = px / script;
  const lineH = full * 1.25;
  const shift = st.vert_align === "superscript" ? -full * 0.35 : st.vert_align === "subscript" ? full * 0.12 : 0;
  const pieces: TextPiece[] = [];
  const rules: TextLayout["rules"] = [];
  const thick = Math.max(1, z);
  /** A line of text from `x`, `width` wide, with its underline. */
  const rule = (x: number, base: number, width: number) => {
    if (width <= 0) return;
    if (st.underline) {
      // Accounting underlines go below the letters that reach under the line.
      const accounting = st.underline_kind === "singleAccounting" || st.underline_kind === "doubleAccounting";
      const y = base + (accounting ? px * 0.24 : 1.5 * z);
      rules.push({ x, y, w: width, h: thick });
      if (st.underline_kind === "double" || st.underline_kind === "doubleAccounting") rules.push({ x, y: y + 2 * thick, w: width, h: thick });
    }
    if (st.strike) rules.push({ x, y: base - px * 0.32, w: width, h: thick });
  };
  const place = (cx: number, cy: number, angle: number, x0: number, x1: number): TextLayout => ({ angle, cx, cy, px, pieces, rules, x0, x1, spills });

  if (rotation === STACKED) {
    // One letter under the other; further lines go to the right.
    const columns = lines.map((l) => [...l]);
    const colW = Math.max(px, ...columns.flat().map((c) => measure(c))) * 1.05;
    const total = colW * columns.length;
    const x = align === "left" ? left : align === "right" ? w - right - total : (w - total) / 2;
    const tall = Math.max(...columns.map((c) => c.length)) * lineH;
    const top = valign === "top" ? pad : valign === "bottom" ? h - pad * 0.6 - tall : (h - tall) / 2;
    columns.forEach((letters, i) =>
      letters.forEach((c, k) => {
        const cw = measure(c);
        const at = x + colW * i + (colW - cw) / 2;
        const base = top + lineH * k + full * 0.95 + shift;
        pieces.push({ t: c, x: at, y: base });
        rule(at, base, cw);
      }),
    );
    return place(0, 0, 0, x, x + total);
  }

  if (angled) {
    const a = (degrees * Math.PI) / 180;
    const [sin, cos] = [Math.abs(Math.sin(a)), Math.cos(a)];
    const W = widest();
    const H = lines.length * lineH;
    const [bw, bh] = [W * cos + H * sin, W * sin + H * cos];
    const cx = align === "right" ? w - right - bw / 2 : align === "left" || align === "fill" ? left + bw / 2 : w / 2;
    const cy = valign === "top" ? pad + bh / 2 : valign === "bottom" ? h - pad * 0.6 - bh / 2 : h / 2;
    // Along the text, its start is at the bottom when it goes up.
    const along = valign === "top" ? (degrees > 0 ? 1 : 0) : valign === "bottom" ? (degrees > 0 ? 0 : 1) : 0.5;
    lines.forEach((l, i) => {
      const lw = measure(l);
      const x = -W / 2 + (W - lw) * along;
      const base = -H / 2 + lineH * i + full * 0.95 + shift;
      pieces.push({ t: l, x, y: base });
      rule(x, base, lw);
    });
    return place(cx, cy, -a, cx - bw / 2, cx + bw / 2);
  }

  const blockH = lines.length * lineH;
  let top = valign === "top" ? pad : valign === "center" ? (h - blockH) / 2 : h - blockH - pad * 0.6;
  let step = lineH;
  if (valign === "justify" || valign === "distributed") {
    const free = h - 1.6 * pad - blockH;
    top = valign === "justify" || lines.length > 1 ? pad : (h - blockH) / 2;
    if (lines.length > 1 && free > 0) step += free / (lines.length - 1);
  }
  let [x0, x1] = [w, 0];
  lines.forEach((l, i) => {
    const base = top + step * i + full * 0.95 + shift;
    const lw = measure(l);
    // The last line of justified text keeps its spaces; distributed text has none.
    const apart = align === "distributed" || (align === "justify" && i < lines.length - 1);
    const parts = apart ? justifiedParts(l, align === "distributed") : [];
    const used = parts.reduce((n, t) => n + measure(t), 0);
    if (parts.length > 1 && used < room) {
      const gap = (room - used) / (parts.length - 1);
      let x = left;
      for (const t of rtl ? parts.reverse() : parts) {
        pieces.push({ t, x, y: base });
        x += measure(t) + gap;
      }
      rule(left, base, room);
      [x0, x1] = [Math.min(x0, left), Math.max(x1, w - right)];
      return;
    }
    const side = spills ?? (align === "right" || (align === "justify" && rtl) ? "right" : align === "center" || align === "centerContinuous" || align === "distributed" || lines[0][0] === "#" && p.numeric ? "center" : "left");
    const x = side === "right" ? w - right - lw : side === "center" ? (w + left - right - lw) / 2 : left;
    pieces.push({ t: l, x, y: base });
    rule(x, base, lw);
    [x0, x1] = [Math.min(x0, x), Math.max(x1, x + lw)];
  });
  return place(0, 0, 0, x0, x1);
}

/** Draws a layout whose cell starts at (`x`, `y`); the caller sets the color
 * and the clip. `font` gives the cell's font at a height in pixels. */
export function drawLayout(ctx: CanvasRenderingContext2D, l: TextLayout, st: CellStyle, x: number, y: number, font: (px: number) => string) {
  ctx.save();
  ctx.font = font(l.px);
  ctx.textAlign = "left";
  ctx.textBaseline = "alphabetic";
  // The pieces are placed by their left edge whatever the reading order.
  ctx.direction = st.reading_order === 2 ? "rtl" : "ltr";
  ctx.translate(x + l.cx, y + l.cy);
  if (l.angle) ctx.rotate(l.angle);
  for (const p of l.pieces) ctx.fillText(p.t, p.x, p.y);
  for (const r of l.rules) ctx.fillRect(r.x, r.y, r.w, r.h);
  ctx.restore();
}

/** The width a cell's text asks of its column; `ctx` has the cell's font. */
export function layoutWidth(ctx: CanvasRenderingContext2D, text: string, st: CellStyle, base: [string, number]): number {
  const px = ((st.size ?? base[1]) * 4) / 3;
  const l = layoutCellText({ text, style: { ...st, shrink: false, align: st.align === "fill" ? "left" : st.align }, w: 1e6, h: 1e6, px, z: 1, indent: 0, measure: (t) => ctx.measureText(t).width });
  if (st.align === "justify" || st.align === "distributed" || st.align === "centerContinuous") return ctx.measureText(text).width;
  // Three spaces a step, near enough in the cell's own font.
  return l.x1 - l.x0 + (st.indent ?? 0) * 3 * ctx.measureText(" ").width;
}
