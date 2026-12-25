/** Where the parts of a text with several fonts go in a cell: on one line or
 * wrapped, aligned, indented, shrunk, rotated or stacked. */
import type { CellStyle, TextRun } from "../api";
import { runStyle } from "../richRuns";
import { degreesOf, STACKED, type TextLayout } from "./cellText";

export interface RichPiece {
  t: string;
  x: number;
  y: number;
  /** The font's height in pixels. */
  px: number;
  style: CellStyle;
}

export interface RichLayout extends Omit<TextLayout, "pieces" | "rules" | "px"> {
  pieces: RichPiece[];
  rules: { x: number; y: number; w: number; h: number; style: CellStyle }[];
}

export interface RichInput {
  runs: TextRun[];
  style: CellStyle;
  w: number;
  h: number;
  z: number;
  indent: number;
  merged?: boolean;
  /** The default font's size in points. */
  baseSize: number;
  /** The width of a text in the font of `style` at `px`. */
  measure: (text: string, style: CellStyle, px: number) => number;
}

const SCRIPT = 0.65;
type Letter = { ch: string; run: number; w: number };

export function layoutRichText(p: RichInput): RichLayout {
  const { style: st, w, h, z } = p;
  const pad = 3 * z;
  const styles = p.runs.map((r) => runStyle(r, st));
  let k = 1;
  const full = (i: number) => (((styles[i].size ?? p.baseSize) * 4) / 3) * z * k;
  const drawn = (i: number) => full(i) * (styles[i].vert_align ? SCRIPT : 1);
  const width = (t: string, i: number) => p.measure(t, styles[i], drawn(i));
  const rotation = st.rotation ?? 0;
  const angled = rotation !== 0 && rotation !== STACKED;
  const degrees = angled ? degreesOf(rotation) : 0;
  const upright = Math.abs(degrees) === 90;
  const align = st.align ?? (st.reading_order === 2 ? "right" : rotation === STACKED ? "center" : "left");
  const valign = st.valign ?? "bottom";
  const left = pad + (align === "left" ? p.indent * (st.indent ?? 0) : 0);
  const right = pad + (align === "right" ? p.indent * (st.indent ?? 0) : 0);
  const room = Math.max(1, w - left - right);
  const wraps = rotation !== STACKED && (!!st.wrap || align === "justify" || align === "distributed" || valign === "justify" || valign === "distributed");

  const split = (limit: number): Letter[][] => {
    const lines: Letter[][] = [[]];
    let used = 0;
    p.runs.forEach((r, run) => {
      for (const ch of r.text) {
        if (ch === "\n") {
          if (wraps || angled || rotation === STACKED) {
            lines.push([]);
            used = 0;
          }
          continue;
        }
        const letter = { ch, run, w: width(ch, run) };
        const line = lines[lines.length - 1];
        if (wraps && line.length && used + letter.w > limit) {
          // At the last space, as the plain text does.
          const space = line.map((l) => l.ch).lastIndexOf(" ");
          const next = space > 0 && ch !== " " ? line.splice(space) : [];
          next.shift();
          lines.push(next);
          used = next.reduce((n, l) => n + l.w, 0);
          if (ch === " ") continue;
        }
        lines[lines.length - 1].push(letter);
        used += letter.w;
      }
    });
    return lines;
  };
  /** The letters of a line as one text for each font. */
  const parts = (line: Letter[]) => {
    const out: { t: string; run: number; w: number }[] = [];
    for (const l of line) {
      const last = out[out.length - 1];
      if (last && last.run === l.run) last.t += l.ch;
      else out.push({ t: l.ch, run: l.run, w: 0 });
    }
    for (const o of out) o.w = width(o.t, o.run);
    return out;
  };
  const limit = !angled ? room : upright ? h - 2 * pad : Infinity;
  let lines = split(limit).map(parts);
  const lineWidth = (l: { w: number }[]) => l.reduce((n, x) => n + x.w, 0);
  const widest = () => Math.max(0, ...lines.map(lineWidth));
  let spills: TextLayout["spills"] = null;
  if (st.shrink && !wraps && rotation !== STACKED && (!angled || upright) && widest() > limit) {
    k = limit / widest();
    lines = split(limit).map(parts);
  } else if (rotation === 0 && !wraps && !p.merged && widest() > room + 0.01) spills = align === "right" ? "right" : align === "center" || align === "centerContinuous" ? "center" : "left";

  const pieces: RichPiece[] = [];
  const rules: RichLayout["rules"] = [];
  const thick = Math.max(1, z);
  const put = (t: string, run: number, x: number, base: number, tw: number) => {
    const style = styles[run];
    const [big, px] = [full(run), drawn(run)];
    const y = base + (style.vert_align === "superscript" ? -big * 0.35 : style.vert_align === "subscript" ? big * 0.12 : 0);
    pieces.push({ t, x, y, px, style });
    if (style.underline) {
      const kind = style.underline_kind;
      const at = y + (kind === "singleAccounting" || kind === "doubleAccounting" ? px * 0.24 : 1.5 * z);
      rules.push({ x, y: at, w: tw, h: thick, style });
      if (kind === "double" || kind === "doubleAccounting") rules.push({ x, y: at + 2 * thick, w: tw, h: thick, style });
    }
    if (style.strike) rules.push({ x, y: y - px * 0.32, w: tw, h: thick, style });
  };
  const cellPx = (((st.size ?? p.baseSize) * 4) / 3) * z * k;
  const tallest = (l: { run: number }[]) => (l.length ? Math.max(...l.map((x) => full(x.run))) : cellPx);
  const place = (cx: number, cy: number, angle: number, x0: number, x1: number): RichLayout => ({ angle, cx, cy, pieces, rules, x0, x1, spills });

  if (rotation === STACKED) {
    const columns = split(Infinity);
    const colW = Math.max(cellPx, ...columns.flat().map((l) => l.w)) * 1.05;
    const total = colW * columns.length;
    const x = align === "left" ? left : align === "right" ? w - right - total : (w - total) / 2;
    const tall = Math.max(...columns.map((c) => c.reduce((n, l) => n + full(l.run) * 1.25, 0)));
    const top = valign === "top" ? pad : valign === "bottom" ? h - pad * 0.6 - tall : (h - tall) / 2;
    columns.forEach((letters, i) => {
      let y = top;
      for (const l of letters) {
        put(l.ch, l.run, x + colW * i + (colW - l.w) / 2, y + full(l.run) * 0.95, l.w);
        y += full(l.run) * 1.25;
      }
    });
    return place(0, 0, 0, x, x + total);
  }

  const heights = lines.map((l) => tallest(l) * 1.25);
  const H = heights.reduce((a, b) => a + b, 0);
  if (angled) {
    const a = (degrees * Math.PI) / 180;
    const [sin, cos] = [Math.abs(Math.sin(a)), Math.cos(a)];
    const W = widest();
    const [bw, bh] = [W * cos + H * sin, W * sin + H * cos];
    const cx = align === "right" ? w - right - bw / 2 : align === "left" ? left + bw / 2 : w / 2;
    const cy = valign === "top" ? pad + bh / 2 : valign === "bottom" ? h - pad * 0.6 - bh / 2 : h / 2;
    const along = valign === "top" ? (degrees > 0 ? 1 : 0) : valign === "bottom" ? (degrees > 0 ? 0 : 1) : 0.5;
    let y = -H / 2;
    lines.forEach((l, i) => {
      let x = -W / 2 + (W - lineWidth(l)) * along;
      for (const t of l) {
        put(t.t, t.run, x, y + tallest(l) * 0.95, t.w);
        x += t.w;
      }
      y += heights[i];
    });
    return place(cx, cy, -a, cx - bw / 2, cx + bw / 2);
  }
  let y = valign === "top" || valign === "justify" ? pad : valign === "center" || valign === "distributed" ? (h - H) / 2 : h - H - pad * 0.6;
  let [x0, x1] = [w, 0];
  lines.forEach((l, i) => {
    const lw = lineWidth(l);
    let x = align === "right" ? w - right - lw : align === "center" || align === "centerContinuous" || align === "distributed" ? (w + left - right - lw) / 2 : left;
    [x0, x1] = [Math.min(x0, x), Math.max(x1, x + lw)];
    for (const t of l) {
      put(t.t, t.run, x, y + tallest(l) * 0.95, t.w);
      x += t.w;
    }
    y += heights[i];
  });
  return place(0, 0, 0, x0, x1);
}

/** Draws a layout whose cell starts at (`x`, `y`). `font` gives the font of a
 * part at a height in pixels, and `color` is for parts without their own. */
export function drawRichLayout(ctx: CanvasRenderingContext2D, l: RichLayout, x: number, y: number, color: string, font: (style: CellStyle, px: number) => string) {
  ctx.save();
  ctx.textAlign = "left";
  ctx.textBaseline = "alphabetic";
  ctx.translate(x + l.cx, y + l.cy);
  if (l.angle) ctx.rotate(l.angle);
  for (const p of l.pieces) {
    ctx.font = font(p.style, p.px);
    ctx.fillStyle = p.style.color ?? color;
    ctx.fillText(p.t, p.x, p.y);
  }
  for (const r of l.rules) {
    ctx.fillStyle = r.style.color ?? color;
    ctx.fillRect(r.x, r.y, r.w, r.h);
  }
  ctx.restore();
}

/** The width a text with several fonts asks of its column, in pixels. */
export function richWidth(ctx: CanvasRenderingContext2D, runs: TextRun[], st: CellStyle | undefined, base: [string, number], font: (style: CellStyle, base: [string, number], zoom: number) => string): number {
  const l = layoutRichText({
    runs,
    style: { ...st, shrink: false, wrap: false },
    w: 1e6,
    h: 1e6,
    z: 1,
    indent: 0,
    baseSize: base[1],
    measure: (t, style, px) => {
      ctx.font = font({ ...style, size: (px * 3) / 4 }, base, 1);
      return ctx.measureText(t).width;
    },
  });
  return l.x1 - l.x0;
}
