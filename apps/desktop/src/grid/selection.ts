// The selection: one active range plus any number of further ranges (Ctrl+click).
// Pure helpers, kept apart from React so they are easy to test.
import { normalize, type Pos, type Range } from "./model";

export interface Selection {
  /** The active range runs from `anchor` to `focus`; `focus` is the active cell. */
  anchor: Pos;
  focus: Pos;
  /** Ranges selected before the active one. While Enter/Tab walks through a
   *  selection they hold all of it, and the active range is just the active cell. */
  extra?: Range[];
}

const covers = (r: Range, p: Pos) => p.r >= r.r0 && p.r <= r.r1 && p.c >= r.c0 && p.c <= r.c1;

export const isOneCell = (r: Range) => r.r0 === r.r1 && r.c0 === r.c1;

/** Every selected range, the active one last. An active cell inside another range adds nothing. */
export function rangesOf(s: Selection): Range[] {
  const active = normalize(s.anchor, s.focus);
  if (!s.extra?.length) return [active];
  if (isOneCell(active) && s.extra.some((r) => covers(r, s.focus))) return s.extra;
  return [...s.extra, active];
}

/** The range that commands for one range work on. */
export function mainRange(s: Selection): Range {
  const all = rangesOf(s);
  return all.length === 1 ? all[0] : normalize(s.anchor, s.focus);
}

/** Ctrl+click: keeps what is selected and starts a new range. */
export const addToSelection = (s: Selection, anchor: Pos, focus: Pos): Selection => ({ anchor, focus, extra: rangesOf(s) });

/** Selects `ranges` with the active cell at the start of the first one. */
export function selectionOf(ranges: Range[]): Selection {
  const at = { r: ranges[0].r0, c: ranges[0].c0 };
  return { anchor: at, focus: at, extra: ranges };
}

/** Moves the end of the active range (Shift+click, Shift+arrow, dragging). */
export function extendSelection(s: Selection, focus: Pos, anchor: Pos = s.anchor): Selection {
  return rangesOf(s).length > 1 ? { anchor, focus, extra: s.extra } : { anchor, focus };
}

export const isSelected = (s: Selection, p: Pos) => rangesOf(s).some((r) => covers(r, p));

/** Enter and Tab inside a selection: the next cell, range after range. Null when one cell is selected. */
export function stepInSelection(s: Selection, from: Pos, move: "down" | "up" | "right" | "left"): Selection | null {
  const all = rangesOf(s);
  if (all.length === 1 && isOneCell(all[0])) return null;
  let i = all.length - 1;
  while (i > 0 && !covers(all[i], from)) i--;
  const rg = all[i];
  const by = move === "down" || move === "right" ? 1 : -1;
  const byRow = move === "down" || move === "up";
  let { r, c } = from;
  let left = false;
  if (byRow) {
    r += by;
    if (r > rg.r1 || r < rg.r0) {
      r = by > 0 ? rg.r0 : rg.r1;
      c += by;
      left = c > rg.c1 || c < rg.c0;
    }
  } else {
    c += by;
    if (c > rg.c1 || c < rg.c0) {
      c = by > 0 ? rg.c0 : rg.c1;
      r += by;
      left = r > rg.r1 || r < rg.r0;
    }
  }
  if (left) {
    const next = all[(i + by + all.length) % all.length];
    [r, c] = by > 0 ? [next.r0, next.c0] : [next.r1, next.c1];
  }
  return { anchor: { r, c }, focus: { r, c }, extra: all };
}

/** How several ranges can be copied (Excel: the same rows or the same columns), in sheet order; null when they cannot. */
export function copyLayout(ranges: Range[]): { ranges: Range[]; sideBySide: boolean } | null {
  const rs = [...ranges].sort((a, b) => a.r0 - b.r0 || a.c0 - b.c0);
  const pairs = rs.slice(1).map((b, i) => [rs[i], b] as const);
  if (pairs.every(([a, b]) => a.r0 === b.r0 && a.r1 === b.r1 && a.c1 < b.c0)) return { ranges: rs, sideBySide: true };
  if (pairs.every(([a, b]) => a.c0 === b.c0 && a.c1 === b.c1 && a.r1 < b.r0)) return { ranges: rs, sideBySide: false };
  return null;
}

/** Whole rows or columns of a selection as sorted spans without overlaps. */
export function lineSpans(ranges: Range[], rows: boolean): [number, number][] {
  const spans = ranges.map((r): [number, number] => (rows ? [r.r0, r.r1] : [r.c0, r.c1])).sort((a, b) => a[0] - b[0]);
  const out: [number, number][] = [];
  for (const [a, b] of spans) {
    const last = out[out.length - 1];
    if (last && a <= last[1] + 1) last[1] = Math.max(last[1], b);
    else out.push([a, b]);
  }
  return out;
}

/** Ctrl+click, or Cmd+click on a Mac (where Ctrl+click is the context menu). */
export function isAddClick(e: { ctrlKey: boolean; metaKey: boolean }, mac = /Mac/.test(globalThis.navigator?.platform ?? "")): boolean {
  return mac ? e.metaKey : e.ctrlKey;
}

/** Commands Excel refuses for several ranges, and those CellX does not do for them yet. */
export const ONE_RANGE_ACTIONS = [
  "cut", "paste", "pasteAs", "pasteSpecial", "formatPainter", "mergeCenter", "fill", "sortAsc", "sortDesc", "sortDialog",
  "toggleFilter", "textToColumns", "removeDuplicates", "subtotal", "group", "ungroup", "dataTable", "formatAsTable",
  "insertChart", "insertPivot", "insertSparklines", "defineName", "zoomToSelection",
] as const;
