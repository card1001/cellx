// 페이지 나누기 미리 보기: the pages `paginate` makes, drawn over the grid and
// dragged like Excel's. Nothing here decides where a page ends.
import type { PageSetup } from "../api";

export interface PagePreview {
  /** The printed range: the print area, else what printing takes. */
  area: { r0: number; c0: number; r1: number; c1: number };
  rowPages: [number, number][];
  colPages: [number, number][];
  overThenDown: boolean;
  manualRows: number[];
  manualCols: number[];
}

export type PageLine = { axis: "row" | "col" } & ({ kind: "break"; at: number } | { kind: "edge"; side: "start" | "end" });

/** A line being dragged to the boundary before row/column `to`. */
export interface PageDrag {
  line: PageLine;
  to: number;
}

/** Screen geometry of one axis. */
export interface ScreenAxis {
  /** Where line `i` starts on screen. */
  pos(i: number): number;
  size(i: number): number;
  zoom: number;
}

const end = (a: ScreenAxis, i: number) => a.pos(i) + a.size(i) * a.zoom;

/** Grabbing distance from a line, in pixels. */
const GRAB = 4;

/** The break or border of the print range under the pointer. `visible*` tell
 * whether a line's place is on screen, not scrolled under the frozen panes. */
export function pageLineAt(p: PagePreview, x: number, y: number, rows: ScreenAxis, cols: ScreenAxis, visibleRow: (y: number, boundary: number) => boolean, visibleCol: (x: number, boundary: number) => boolean): PageLine | null {
  const { r0, c0, r1, c1 } = p.area;
  const near = (a: ScreenAxis, boundary: number, at: number, visible: (v: number, b: number) => boolean) => {
    const v = boundary > 1 ? end(a, boundary - 1) : a.pos(1);
    return visible(v, boundary) && Math.abs(at - v) <= GRAB;
  };
  const inCols = x >= cols.pos(c0) - GRAB && x <= end(cols, c1) + GRAB;
  const inRows = y >= rows.pos(r0) - GRAB && y <= end(rows, r1) + GRAB;
  if (inCols) {
    for (const [side, b] of [["end", r1 + 1], ["start", r0]] as const) if (near(rows, b, y, visibleRow)) return { axis: "row", kind: "edge", side };
  }
  if (inRows) {
    for (const [side, b] of [["end", c1 + 1], ["start", c0]] as const) if (near(cols, b, x, visibleCol)) return { axis: "col", kind: "edge", side };
  }
  if (inCols) for (const [at] of p.rowPages.slice(1)) if (near(rows, at, y, visibleRow)) return { axis: "row", kind: "break", at };
  if (inRows) for (const [at] of p.colPages.slice(1)) if (near(cols, at, x, visibleCol)) return { axis: "col", kind: "break", at };
  return null;
}

/**
 * The page setup after a drag, or null when it changes nothing. A break moved
 * becomes manual; dragged out of the range it goes; a border moves the print
 * area. A break moved further than a page holds shrinks the scale so that the
 * page does fit, keeping the breaks before it where they were.
 */
export function dragPageLine(
  setup: PageSetup,
  preview: PagePreview,
  drag: PageDrag,
  pages: (s: PageSetup) => { scale: number; rowPages: [number, number][]; colPages: [number, number][] },
): PageSetup | null {
  const { line, to } = drag;
  const rows = line.axis === "row";
  const [a0, a1] = rows ? [preview.area.r0, preview.area.r1] : [preview.area.c0, preview.area.c1];
  if (line.kind === "edge") {
    const [s, e] = line.side === "start" ? [Math.max(1, Math.min(to, a1)), a1] : [a0, Math.max(a0, to - 1)];
    if (s === a0 && e === a1) return null;
    const area = rows ? { ...preview.area, r0: s, r1: e } : { ...preview.area, c0: s, c1: e };
    return { ...setup, print_area: area };
  }
  const from = line.at;
  if (to === from) return null;
  const key = rows ? "row_breaks" : "col_breaks";
  const inside = to > a0 && to <= a1;
  if (!inside && !setup[key].includes(from)) return null;
  const sorted = (list: number[]) => [...new Set(list)].sort((a, b) => a - b);
  let next: PageSetup = { ...setup, [key]: sorted([...setup[key].filter((b) => b !== from), ...(inside ? [to] : [])]) };
  if (!inside || to < from) return next;
  const starts = (s: PageSetup) => (rows ? pages(s).rowPages : pages(s).colPages).slice(1).map((p) => p[0]);
  const before = (rows ? preview.rowPages : preview.colPages).slice(1).map((p) => p[0]).filter((b) => b < from);
  const prev = Math.max(a0, ...before, ...next[key].filter((b) => b < to));
  const fits = (s: PageSetup) => !starts(s).some((b) => b > prev && b < to);
  if (fits(next)) return next;
  // Pages before keep their ends while the scale goes down.
  next = { ...next, [key]: sorted([...next[key], ...before]), fit: "None", fit_pages: null };
  let [lo, hi] = [10, Math.max(10, Math.floor(pages(setup).scale * 100))];
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    if (fits({ ...next, scale: mid })) lo = mid;
    else hi = mid - 1;
  }
  return { ...next, scale: lo === 100 ? null : lo };
}

/** The pages of the rows `a`..`b` among `list`, by index. */
function overlapping(list: [number, number][], a: number, b: number): number[] {
  const out: number[] = [];
  list.forEach(([s, e], i) => e >= a && s <= b && out.push(i));
  return out;
}

export function pageIndex(p: PagePreview, rp: number, cp: number): number {
  return p.overThenDown ? rp * p.colPages.length + cp : cp * p.rowPages.length + rp;
}

/**
 * The preview inside one pane of the grid, which shows rows `rs` and columns
 * `cs`: cells outside the range greyed, breaks (dashed when automatic), the
 * range's border and the page numbers. The caller has clipped to the pane.
 */
export function drawPagePreview(
  ctx: CanvasRenderingContext2D,
  p: PagePreview,
  pane: { clip: [number, number, number, number]; rs: number[]; cs: number[] },
  rows: ScreenAxis,
  cols: ScreenAxis,
  label: (page: number) => string,
  font: (px: number) => string,
) {
  const { rs, cs, clip } = pane;
  if (!rs.length || !cs.length) return;
  const { area } = p;
  const inR = rs.filter((r) => r >= area.r0 && r <= area.r1);
  const inC = cs.filter((c) => c >= area.c0 && c <= area.c1);
  const span = (a: ScreenAxis, list: number[]) => [a.pos(list[0]), end(a, list[list.length - 1])];
  ctx.save();
  ctx.fillStyle = "rgba(128, 128, 128, 0.6)";
  ctx.beginPath();
  ctx.rect(...clip);
  if (inR.length && inC.length) {
    const [y0, y1] = span(rows, inR);
    const [x0, x1] = span(cols, inC);
    ctx.rect(x0, y0, x1 - x0, y1 - y0);
  }
  ctx.fill("evenodd");
  if (!inR.length || !inC.length) return ctx.restore();

  // A page's extent within the lines this pane shows (frozen or scrolled).
  const extent = (a: ScreenAxis, shown: number[], s: number, e: number) => [a.pos(Math.max(s, shown[0])), end(a, Math.min(e, shown[shown.length - 1]))];
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillStyle = "rgba(100, 116, 139, 0.35)";
  const rowList = overlapping(p.rowPages, inR[0], inR[inR.length - 1]);
  const colList = overlapping(p.colPages, inC[0], inC[inC.length - 1]);
  for (const rp of rowList) {
    const [y0, y1] = extent(rows, inR, ...p.rowPages[rp]);
    for (const cp of colList) {
      const [x0, x1] = extent(cols, inC, ...p.colPages[cp]);
      const text = label(pageIndex(p, rp, cp) + 1);
      ctx.font = font(100);
      const px = Math.min((100 * (x1 - x0) * 0.6) / Math.max(1, ctx.measureText(text).width), (y1 - y0) * 0.5, 48 * rows.zoom);
      if (px < 6) continue;
      ctx.font = font(px);
      ctx.fillText(text, (x0 + x1) / 2, (y0 + y1) / 2);
    }
  }

  ctx.strokeStyle = "#1d4ed8";
  const [ax0, ax1] = [cols.pos(area.c0 >= cs[0] ? area.c0 : inC[0]), end(cols, inC[inC.length - 1])];
  const [ay0, ay1] = [rows.pos(area.r0 >= rs[0] ? area.r0 : inR[0]), end(rows, inR[inR.length - 1])];
  const line = (x0: number, y0: number, x1: number, y1: number) => {
    ctx.beginPath();
    ctx.moveTo(x0, y0);
    ctx.lineTo(x1, y1);
    ctx.stroke();
  };
  ctx.lineWidth = 2;
  const breaks = (list: [number, number][], manual: number[], shown: number[], draw: (at: number) => void) => {
    for (const [at] of list.slice(1)) {
      if (at < shown[0] || at > shown[shown.length - 1]) continue;
      ctx.setLineDash(manual.includes(at) ? [] : [7, 5]);
      draw(at);
    }
  };
  breaks(p.rowPages, p.manualRows, inR, (at) => line(ax0, rows.pos(at), ax1, rows.pos(at)));
  breaks(p.colPages, p.manualCols, inC, (at) => line(cols.pos(at), ay0, cols.pos(at), ay1));
  ctx.setLineDash([]);
  ctx.lineWidth = 3;
  if (rs.includes(area.r0)) line(ax0, rows.pos(area.r0), ax1, rows.pos(area.r0));
  if (rs.includes(area.r1)) line(ax0, ay1, ax1, ay1);
  if (cs.includes(area.c0)) line(cols.pos(area.c0), ay0, cols.pos(area.c0), ay1);
  if (cs.includes(area.c1)) line(ax1, ay0, ax1, ay1);
  ctx.restore();
}
