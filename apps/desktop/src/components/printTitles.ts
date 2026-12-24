// 인쇄 제목 (rows repeated at the top and columns at the left of the pages) and
// the range a sheet prints, shared by the printed pages and the screen's page
// break lines.
import type { ChartAnchor } from "../api";
import { axis, extendToObjects } from "./printObjects";

export type Span = [number, number];

const span = (a: number, b: number, max: number): Span | null => (a >= 1 && b >= 1 && a <= max && b <= max ? [Math.min(a, b), Math.max(a, b)] : null);

const columnNumber = (s: string) => [...s.toUpperCase()].reduce((n, c) => n * 26 + c.charCodeAt(0) - 64, 0);

export function columnName(c: number): string {
  let s = "";
  while (c > 0) {
    const m = (c - 1) % 26;
    s = String.fromCharCode(65 + m) + s;
    c = Math.floor((c - 1) / 26);
  }
  return s;
}

/** `1:2`, `$1:$2` or `1`; null when it names no rows. */
export function parseTitleRows(text: string): Span | null {
  const m = /^\$?(\d+)(?::\$?(\d+))?$/.exec(text.trim());
  return m ? span(Number(m[1]), Number(m[2] ?? m[1]), 1048576) : null;
}

/** `A:B`, `$A:$B` or `A`; null when it names no columns. */
export function parseTitleCols(text: string): Span | null {
  const m = /^\$?([a-z]{1,3})(?::\$?([a-z]{1,3}))?$/i.exec(text.trim());
  return m ? span(columnNumber(m[1]), columnNumber(m[2] ?? m[1]), 16384) : null;
}

export const formatTitleRows = (t: Span | null | undefined) => (t ? `${t[0]}:${t[1]}` : "");
export const formatTitleCols = (t: Span | null | undefined) => (t ? `${columnName(t[0])}:${columnName(t[1])}` : "");

/**
 * What repeats on a page starting at row or column `start` with `room` for
 * titles and cells: the title lines before it. None when they alone would fill
 * the page, which would leave no room for the sheet itself.
 */
export function repeating(titles: Span | null | undefined, size: (i: number) => number): (start: number, room: number) => { lines: Span | null; length: number } {
  const pos = titles ? axis(titles[0], size) : null;
  return (start, room) => {
    if (!titles || !pos || start <= titles[0]) return { lines: null, length: 0 };
    const last = Math.min(titles[1], start - 1);
    const length = pos(last + 1);
    return length < room ? { lines: [titles[0], last], length } : { lines: null, length: 0 };
  };
}

/**
 * The range a whole sheet prints: its print area, or else its used cells
 * widened to take in every printed object (at most 20,001 rows).
 */
export function printRange(
  area: { r0: number; c0: number; r1: number; c1: number } | null | undefined,
  lastRow: number,
  lastCol: number,
  anchors: ChartAnchor[],
  colWidth: (c: number) => number,
  rowHeight: (r: number) => number,
) {
  const rg = area ?? extendToObjects({ r0: 1, c0: 1, r1: Math.max(1, lastRow), c1: Math.max(1, lastCol) }, anchors, colWidth, rowHeight);
  return { r0: rg.r0, c0: rg.c0, r1: Math.min(rg.r1, rg.r0 + 20000), c1: rg.c1 };
}

/**
 * The cell ranges to read besides the printed `range` itself: title rows above
 * it, title columns left of it and the corner where the two meet.
 */
export function titleStrips(
  range: { r0: number; c0: number; r1: number; c1: number },
  rows: Span | null | undefined,
  cols: Span | null | undefined,
): { r0: number; c0: number; r1: number; c1: number }[] {
  // Titles longer than this never fit on a page.
  const before = (t: Span | null | undefined, from: number): Span | null => (t && t[0] < from ? [t[0], Math.min(t[1], from - 1, t[0] + 999)] : null);
  const r = before(rows, range.r0);
  const c = before(cols, range.c0);
  const out = [];
  if (r) out.push({ r0: r[0], c0: range.c0, r1: r[1], c1: range.c1 });
  if (c) out.push({ r0: range.r0, c0: c[0], r1: range.r1, c1: c[1] });
  if (r && c) out.push({ r0: r[0], c0: c[0], r1: r[1], c1: c[1] });
  return out;
}
