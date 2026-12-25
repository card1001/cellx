/** Pattern and gradient fills, and the lines of borders, for the grid (canvas)
 * and for printing (an SVG image as the cell's background). */
import type { CellStyle } from "../api";

/** Which dots of a small tile the pattern draws, one string per row. The
 * shapes are the usual ones of the 18 patterns; Excel's own bitmaps are not
 * published. */
const TILES: Record<string, string[]> = {
  gray0625: ["#.......", "........", "....#...", "........"],
  gray125: ["#...", "....", "..#.", "...."],
  lightGray: ["#...", "..#."],
  mediumGray: ["#.", ".#"],
  darkGray: [".###", "##.#"],
  darkHorizontal: ["#", "#", ".", "."],
  darkVertical: ["##.."],
  darkDown: ["##..", ".##.", "..##", "#..#"],
  darkUp: ["..##", ".##.", "##..", "#..#"],
  darkGrid: ["##..", "##..", "..##", "..##"],
  darkTrellis: ["####", ".##.", "####", "#..#"],
  lightHorizontal: ["#", ".", ".", "."],
  lightVertical: ["#..."],
  lightDown: ["#...", ".#..", "..#.", "...#"],
  lightUp: ["...#", "..#.", ".#..", "#..."],
  lightGrid: ["####", "#...", "#...", "#..."],
  lightTrellis: ["#...", ".#.#", "..#.", ".#.#"],
};

export const PATTERNS = Object.keys(TILES);

const tiles = new Map<string, HTMLCanvasElement>();

function tile(name: string, color: string): HTMLCanvasElement | null {
  const rows = TILES[name];
  if (!rows) return null;
  const key = `${name}|${color}`;
  let t = tiles.get(key);
  if (!t) {
    t = document.createElement("canvas");
    t.width = rows[0].length;
    t.height = rows.length;
    const ctx = t.getContext("2d");
    if (!ctx) return null;
    ctx.fillStyle = color;
    rows.forEach((row, y) => [...row].forEach((dot, x) => dot === "#" && ctx.fillRect(x, y, 1, 1)));
    if (tiles.size > 200) tiles.clear();
    tiles.set(key, t);
  }
  return t;
}

type Rect = { x: number; y: number; w: number; h: number };

/** The two ends of a linear gradient's line: 0° goes to the right and 90°
 * down, and the line reaches the corners at any angle. */
export function gradientLine(degree: number, w: number, h: number): [number, number, number, number] {
  const a = (degree * Math.PI) / 180;
  const [dx, dy] = [Math.cos(a), Math.sin(a)];
  const half = (Math.abs(w * dx) + Math.abs(h * dy)) / 2;
  const at = (n: number) => Math.round(n * 1000) / 1000 + 0;
  return [at(w / 2 - dx * half), at(h / 2 - dy * half), at(w / 2 + dx * half), at(h / 2 + dy * half)];
}

const channels = (c: string) => [1, 3, 5].map((i) => parseInt(c.slice(i, i + 2), 16));

/** The color of a gradient at `at` (0 to 1). */
export function colorAt(stops: [number, string][], at: number): string {
  const sorted = [...stops].sort((a, b) => a[0] - b[0]);
  if (!sorted.length) return "#ffffff";
  const next = sorted.findIndex(([p]) => p >= at);
  if (next === 0) return sorted[0][1];
  if (next < 0) return sorted[sorted.length - 1][1];
  const [[a, from], [b, to]] = [sorted[next - 1], sorted[next]];
  const t = b > a ? (at - a) / (b - a) : 1;
  const [x, y] = [channels(from), channels(to)];
  return `#${x.map((v, i) => Math.round(v + (y[i] - v) * t).toString(16).padStart(2, "0")).join("")}`;
}

const PATH_STEPS = 24;

/** The rectangles of a path gradient, the outermost first: its colors go from
 * the inner rectangle out to the edges of the cell. */
export function pathRects(inner: number[], w: number, h: number): (Rect & { at: number })[] {
  const [left, right, top, bottom] = inner;
  return Array.from({ length: PATH_STEPS + 1 }, (_, i) => {
    const at = 1 - i / PATH_STEPS;
    const k = 1 - at;
    return { x: w * left * k, y: h * top * k, w: Math.max(0, w * (1 - (left + right) * k)), h: Math.max(0, h * (1 - (top + bottom) * k)), at };
  });
}

export const hasSpecialFill = (st: CellStyle | undefined): boolean => !!(st?.pattern || st?.gradient);

/** Draws a pattern or a gradient over the cell's base color. */
export function drawSpecialFill(ctx: CanvasRenderingContext2D, st: CellStyle, x: number, y: number, w: number, h: number) {
  if (st.gradient) {
    const g = st.gradient;
    ctx.save();
    ctx.translate(x, y);
    if (g.path) {
      ctx.beginPath();
      ctx.rect(0, 0, w, h);
      ctx.clip();
      for (const r of pathRects(g.inner ?? [0, 0, 0, 0], w, h)) {
        ctx.fillStyle = colorAt(g.stops, r.at);
        ctx.fillRect(r.x, r.y, r.w, r.h);
      }
    } else {
      const line = ctx.createLinearGradient(...gradientLine(g.degree, w, h));
      for (const [at, color] of g.stops) line.addColorStop(Math.min(1, Math.max(0, at)), color);
      ctx.fillStyle = line;
      ctx.fillRect(0, 0, w, h);
    }
    ctx.restore();
  } else if (st.pattern) {
    const t = tile(st.pattern.name, st.pattern.color);
    const p = t && ctx.createPattern(t, "repeat");
    if (!p) return;
    ctx.fillStyle = p;
    ctx.fillRect(x, y, w, h);
  }
}

/** The CSS background of a printed cell with a pattern or a gradient. */
export function specialFillCss(st: CellStyle, w: number, h: number): string | undefined {
  let body = "";
  let size = "";
  let [tw, th] = [w, h];
  if (st.gradient) {
    const g = st.gradient;
    if (g.path) {
      body = pathRects(g.inner ?? [0, 0, 0, 0], w, h)
        .map((r) => `<rect x="${r.x}" y="${r.y}" width="${r.w}" height="${r.h}" fill="${colorAt(g.stops, r.at)}"/>`)
        .join("");
    } else {
      const [x1, y1, x2, y2] = gradientLine(g.degree, w, h);
      const stops = g.stops.map(([at, c]) => `<stop offset="${at}" stop-color="${c}"/>`).join("");
      body = `<linearGradient id="g" gradientUnits="userSpaceOnUse" x1="${x1}" y1="${y1}" x2="${x2}" y2="${y2}">${stops}</linearGradient><rect width="${w}" height="${h}" fill="url(#g)"/>`;
    }
    size = " / 100% 100% no-repeat";
  } else if (st.pattern) {
    const rows = TILES[st.pattern.name];
    if (!rows) return undefined;
    [tw, th] = [rows[0].length, rows.length];
    const dots = rows.flatMap((row, y) => [...row].flatMap((dot, x) => (dot === "#" ? [`M${x} ${y}h1v1h-1z`] : [])));
    body = `<path shape-rendering="crispEdges" d="${dots.join("")}" fill="${st.pattern.color}"/>`;
  } else return undefined;
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${tw}" height="${th}" viewBox="0 0 ${tw} ${th}" preserveAspectRatio="none">${body}</svg>`;
  return `url("data:image/svg+xml,${encodeURIComponent(svg)}") 0 0${size}${st.fill ? ` ${st.fill}` : ""}`;
}

export function borderWidth(style: string): number {
  if (style.startsWith("medium") || style === "slantdashdot") return 2;
  if (style === "thick" || style === "double") return 3;
  return 1;
}

const DASHES: Record<string, number[]> = {
  hair: [1, 1],
  dotted: [2, 2],
  dashed: [3, 1],
  dashdot: [8, 3, 3, 3],
  dashdotdot: [8, 3, 3, 3, 3, 3],
  mediumdashed: [9, 3],
  mediumdashdot: [9, 3, 3, 3],
  mediumdashdotdot: [9, 3, 3, 3, 3, 3],
  slantdashdot: [10, 2, 4, 2],
};

export const borderDash = (style: string): number[] => DASHES[style] ?? [];

/** The diagonals of a cell from corner to corner: "\" first, then "/". */
export function diagonals(st: CellStyle | undefined, w: number, h: number): [number, number, number, number][] {
  if (!st?.diagonal) return [];
  const out: [number, number, number, number][] = [];
  if (st.diagonal_down) out.push([0, 0, w, h]);
  if (st.diagonal_up) out.push([0, h, w, 0]);
  return out;
}

export function drawDiagonals(ctx: CanvasRenderingContext2D, st: CellStyle, x: number, y: number, w: number, h: number) {
  if (!st.diagonal) return;
  const { style, color } = st.diagonal;
  ctx.save();
  ctx.beginPath();
  ctx.rect(x, y, w, h);
  ctx.clip();
  ctx.strokeStyle = color;
  ctx.setLineDash(borderDash(style));
  const double = style === "double";
  ctx.lineWidth = double ? 1 : borderWidth(style);
  ctx.beginPath();
  for (const [x0, y0, x1, y1] of diagonals(st, w, h)) {
    for (const d of double ? [-1.5, 1.5] : [0]) {
      ctx.moveTo(x + x0, y + y0 + d);
      ctx.lineTo(x + x1, y + y1 + d);
    }
  }
  ctx.stroke();
  ctx.restore();
}
