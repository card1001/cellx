// Text wider than its cell goes on over the empty cells beside it, as in Excel.
// The grid and printing share these rules.
import type { CellStyle } from "../api";
import { degreesOf, type TextLayout } from "./cellText";

/** Columns a text may cross on each side. */
export const SPILL_LIMIT = 40;

export type Side = "left" | "right" | "center";

/**
 * The columns `from`..`to` a text in column `c` may be drawn over. `align` is
 * the side the text is placed by ("left" goes on to the right), `needed` the
 * width it asks for and `width`/`isEmpty` describe its row. Centered text takes
 * the same room on both sides.
 */
export function spillColumns(p: { c: number; align: Side; needed: number; width(c: number): number; isEmpty(c: number): boolean; count: number }): { from: number; to: number } {
  const own = p.width(p.c);
  let [from, to] = [p.c, p.c];
  const extra = p.needed - own;
  if (extra <= 0) return { from, to };
  if (p.align !== "right") {
    const want = p.align === "center" ? extra / 2 : extra;
    for (let got = 0; got < want && to < p.count && to - p.c < SPILL_LIMIT - 1 && p.isEmpty(to + 1); ) got += p.width(++to);
  }
  if (p.align !== "left") {
    const want = p.align === "center" ? extra / 2 : extra;
    for (let got = 0; got < want && from > 1 && p.c - from < SPILL_LIMIT - 1 && p.isEmpty(from - 1); ) got += p.width(--from);
  }
  return { from, to };
}

/**
 * Where a laid out text (rotated, indented, rich…) goes on past a cell `w` wide,
 * and the width it asks for; null when it stays inside. `pad` is half the
 * cell's padding, zoomed.
 */
export function layoutOverflow(l: Pick<TextLayout, "angle" | "spills" | "x0" | "x1">, st: CellStyle, w: number, pad: number): { side: Side; needed: number } | null {
  const angled = l.angle && Math.abs(degreesOf(st.rotation ?? 0)) !== 90 && (l.x0 < 0 || l.x1 > w);
  const side: Side | null = l.spills ?? (angled ? (l.x0 < 0 && l.x1 > w ? "center" : l.x0 < 0 ? "right" : "left") : null);
  if (!side) return null;
  const needed = side === "left" ? l.x1 + pad : side === "right" ? w - l.x0 + pad : l.x1 - l.x0 + 2 * pad;
  return { side, needed };
}
