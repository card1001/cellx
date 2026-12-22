// 빠른 분석: what the panel offers for a selection, and the formulas of its totals.
// Pure helpers plus the totals command; cells are only ever sampled.
import type { ChartKind, Range, Viewport } from "./api";
import { colName } from "./grid/model";

export const SAMPLE_ROWS = 50;
export const SAMPLE_COLS = 10;
/** More formula cells than this are not written at once. */
export const MAX_TOTAL_CELLS = 100_000;
/** How far past the selection a free row or column is looked for. */
const MAX_SEARCH = 1000;
const STORE = "cellx.quickAnalysis";

export function loadQuickButton(): boolean {
  try {
    return localStorage.getItem(STORE) !== "off";
  } catch {
    return true;
  }
}
export function saveQuickButton(on: boolean) {
  try {
    localStorage.setItem(STORE, on ? "on" : "off");
  } catch {
    /* Session only. */
  }
}

type CellReader = (sheet: number, r0: number, c0: number, r1: number, c1: number, formulas?: boolean) => Promise<Viewport>;

/** The top-left corner of a selection, at most SAMPLE_ROWS × SAMPLE_COLS. */
export function sampleRange(r: Range): Range {
  return { r0: r.r0, c0: r.c0, r1: Math.min(r.r1, r.r0 + SAMPLE_ROWS - 1), c1: Math.min(r.c1, r.c0 + SAMPLE_COLS - 1) };
}

export interface Shape {
  /** The first row holds column names. */
  header: boolean;
  /** The first column holds row names (text or dates). */
  labels: boolean;
  /** The labels are dates or months. */
  dates: boolean;
  /** Sampled columns with numbers, the label column excluded. */
  numericCols: number;
  negative: boolean;
  /** Rows below the header, of the whole selection. */
  rows: number;
}

const DATE = /^\s*(\d{2,4}[-./]\s?\d{1,2}([-./]|\s*$)|\d{1,2}[-/]\d{1,2}([-/]\d{2,4})?\s*$|\d{2,4}\s*[년年]|\d{1,2}\s*[월月]|(jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\b)/i;

export function shapeOf(view: Viewport, range: Range): Shape {
  const s = sampleRange(range);
  const at = new Map(view.cells.filter((c) => c.text !== "").map((c) => [`${c.row}:${c.col}`, c]));
  const row = (r: number) => Array.from({ length: s.c1 - s.c0 + 1 }, (_, i) => at.get(`${r}:${s.c0 + i}`));
  const column = (c: number, from: number) => Array.from({ length: Math.max(0, s.r1 - from + 1) }, (_, i) => at.get(`${from + i}:${c}`)).filter((x) => x !== undefined);

  const first = row(s.r0);
  const header =
    s.r1 > s.r0 &&
    first.some((c) => c) &&
    first.every((c) => !c || !c.numeric) &&
    Array.from({ length: s.r1 - s.r0 }, (_, i) => row(s.r0 + 1 + i)).some((cells) => cells.some((c) => c?.numeric));
  const from = s.r0 + (header ? 1 : 0);
  const head = column(s.c0, from);
  const dates = head.length > 0 && head.every((c) => DATE.test(c.text));
  const labels = s.c1 > s.c0 && head.length > 0 && (dates || head.every((c) => !c.numeric));
  let numericCols = 0;
  let negative = false;
  for (let c = s.c0 + (labels ? 1 : 0); c <= s.c1; c++) {
    const numbers = column(c, from).filter((x) => x.numeric);
    if (numbers.length) numericCols++;
    if (numbers.some((x) => /^\s*[-(▲△]/.test(x.text))) negative = true;
  }
  return { header, labels, dates, numericCols, negative, rows: range.r1 - from + 1 };
}

/** A few chart types that suit the data; none without numbers. */
export function suggestCharts(s: Shape): ChartKind[] {
  if (!s.numericCols) return [];
  const out: ChartKind[] = [];
  if (s.dates) out.push("Line", "Column", "Area");
  else if (s.labels) {
    out.push("Column", "Bar");
    if (s.numericCols === 1 && s.rows >= 2 && s.rows <= 8 && !s.negative) out.push("Pie");
    if (s.rows > 12) out.push("Line");
  } else if (s.numericCols >= 2) out.push("Scatter", "Line", "Column");
  else {
    out.push("Column", "Line");
    if (s.rows >= 20) out.push("Histogram");
  }
  return out;
}

export type TotalFn = "sum" | "average" | "count" | "percent" | "running";
export type TotalDir = "below" | "right";

/** The cells the totals are computed from: the selection without its names. */
export function totalsBody(range: Range, s: Pick<Shape, "header" | "labels">): Range | null {
  const body = { r0: range.r0 + (s.header ? 1 : 0), c0: range.c0 + (s.labels ? 1 : 0), r1: range.r1, c1: range.c1 };
  return body.r0 <= body.r1 && body.c0 <= body.c1 ? body : null;
}

const abs = (r: number, c: number) => `$${colName(c)}$${r}`;

/** The formulas in row (below) or column (right) `at`, one per column or row of `body`. */
export function totalCells(fn: TotalFn, dir: TotalDir, body: Range, at: number): [number, number, string][] {
  const below = dir === "below";
  const out: [number, number, string][] = [];
  const all = `${abs(body.r0, body.c0)}:${abs(body.r1, body.c1)}`;
  for (let i = below ? body.c0 : body.r0; i <= (below ? body.c1 : body.r1); i++) {
    const line = below ? `${colName(i)}${body.r0}:${colName(i)}${body.r1}` : `${colName(body.c0)}${i}:${colName(body.c1)}${i}`;
    let formula: string;
    if (fn === "sum") formula = `=SUM(${line})`;
    else if (fn === "average") formula = `=AVERAGE(${line})`;
    else if (fn === "count") formula = `=COUNTA(${line})`;
    else if (fn === "percent") formula = `=SUM(${line})/SUM(${all})`;
    // A running total goes along the totals: across the columns below, down the rows at the right.
    else if (below) formula = `=SUM($${colName(body.c0)}${body.r0}:${colName(i)}${body.r1})`;
    else formula = `=SUM(${colName(body.c0)}$${body.r0}:${colName(body.c1)}${i})`;
    out.push(below ? [at, i, formula] : [i, at, formula]);
  }
  return out;
}

export interface TotalPlan {
  cells: [number, number, string][];
  /** The formulas alone, without the name written next to them. */
  target: Range;
  /** The row or column used, and whether it is the one right after the selection. */
  at: number;
  adjacent: boolean;
}

export type TotalError = "empty" | "tooLarge" | "noRoom";

/**
 * Where totals of `range` go and what they are. They take the first row (column)
 * after the selection that is empty along it, so nothing is ever overwritten.
 */
export async function planTotals(p: {
  sheet: number;
  fn: TotalFn;
  dir: TotalDir;
  range: Range;
  /** The sheet's used area: a whole row or column selection stops there. */
  lastRow: number;
  lastCol: number;
  label: string;
  viewport: CellReader;
}): Promise<TotalPlan | TotalError> {
  const range = { ...p.range, r1: Math.min(p.range.r1, p.lastRow), c1: Math.min(p.range.c1, p.lastCol) };
  if (range.r0 > range.r1 || range.c0 > range.c1) return "empty";
  const s = sampleRange(range);
  const shape = shapeOf(await p.viewport(p.sheet, s.r0, s.c0, s.r1, s.c1), range);
  const body = totalsBody(range, shape);
  if (!body) return "empty";
  const below = p.dir === "below";
  if ((below ? body.c1 - body.c0 : body.r1 - body.r0) + 1 > MAX_TOTAL_CELLS) return "tooLarge";
  const end = below ? range.r1 : range.c1;
  const limit = below ? 1_048_576 : 16_384;
  for (let at = end + 1; at <= Math.min(limit, end + MAX_SEARCH); at++) {
    const v = below ? await p.viewport(p.sheet, at, range.c0, at, range.c1, true) : await p.viewport(p.sheet, range.r0, at, range.r1, at, true);
    if (v.cells.some((c) => c.text !== "")) continue;
    const cells = totalCells(p.fn, p.dir, body, at);
    if (below && shape.labels) cells.unshift([at, range.c0, p.label]);
    if (!below && shape.header) cells.unshift([range.r0, at, p.label]);
    const target = below ? { r0: at, c0: body.c0, r1: at, c1: body.c1 } : { r0: body.r0, c0: at, r1: body.r1, c1: at };
    return { cells, target, at, adjacent: at === end + 1 };
  }
  return "noRoom";
}

/** Where the button goes: past the bottom-right corner, clear of the fill handle. */
export function buttonPosition(
  sel: { x: number; y: number; w: number; h: number },
  view: { width: number; height: number },
  size = 22,
): { x: number; y: number } | null {
  // Nothing of the selection on screen: no button.
  if (sel.x + sel.w <= 0 || sel.y + sel.h <= 0 || sel.x >= view.width || sel.y >= view.height) return null;
  const gap = 7;
  const place = (corner: number, extent: number) => {
    if (corner + gap + size <= extent) return corner + gap;
    // Near or past the edge: before the corner if it is on screen, else at the edge.
    return Math.max(0, Math.min(corner - gap - size, extent - size));
  };
  return { x: place(sel.x + sel.w, view.width), y: place(sel.y + sel.h, view.height) };
}
