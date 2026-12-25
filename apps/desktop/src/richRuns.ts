/** 서식 있는 텍스트: the parts of a cell's text with their own fonts, while they
 * are edited. The core stores them (`rich_text.rs`). */
import type { CellStyle, RunFont, TextRun } from "./api";

export const runsText = (runs: TextRun[]): string => runs.map((r) => r.text).join("");

const sameFont = (a?: RunFont, b?: RunFont): boolean => {
  if (a === b) return true;
  if (!a || !b) return false;
  const keys = new Set([...Object.keys(a), ...Object.keys(b)]) as Set<keyof RunFont>;
  return [...keys].every((k) => JSON.stringify(a[k] ?? null) === JSON.stringify(b[k] ?? null));
};

/** Without empty parts, and with neighbours in the same font joined. */
export function tidy(runs: TextRun[]): TextRun[] {
  const out: TextRun[] = [];
  for (const r of runs) {
    if (!r.text) continue;
    const last = out[out.length - 1];
    if (last && sameFont(last.font, r.font)) out[out.length - 1] = { ...last, text: last.text + r.text };
    else out.push(r);
  }
  return out;
}

/** The parts between two positions of the text. */
export function sliceRuns(runs: TextRun[], from: number, to: number): TextRun[] {
  const out: TextRun[] = [];
  let at = 0;
  for (const r of runs) {
    const text = r.text.slice(Math.max(0, from - at), Math.max(0, to - at));
    if (text) out.push({ ...r, text });
    at += r.text.length;
  }
  return out;
}

/** The part a letter typed at `at` joins: the one before it, as in Excel. */
export function runAt(runs: TextRun[], at: number): TextRun | undefined {
  let end = 0;
  for (const r of runs) {
    end += r.text.length;
    if (at <= end && r.text) return r;
  }
  return runs[runs.length - 1];
}

/** The parts of an edited text: what stayed keeps its font, and what was typed
 * takes the font of the letter before it. */
export function retype(runs: TextRun[], text: string): TextRun[] {
  const old = runsText(runs);
  if (old === text) return runs;
  const most = Math.min(old.length, text.length);
  let start = 0;
  while (start < most && old[start] === text[start]) start++;
  let end = 0;
  while (end < most - start && old[old.length - 1 - end] === text[text.length - 1 - end]) end++;
  const typed = text.slice(start, text.length - end);
  return tidy([...sliceRuns(runs, 0, start), ...(typed ? [{ ...runAt(runs, start), text: typed }] : []), ...sliceRuns(runs, old.length - end, old.length)]);
}

/** Changes the font of the letters from `from` to `to`. A part in the cell's
 * font starts from `base`, that font spelled out. */
export function formatRuns(runs: TextRun[], from: number, to: number, change: Partial<RunFont>, base: RunFont): TextRun[] {
  const middle = sliceRuns(runs, from, to).map((r) => {
    const font: RunFont = { ...(r.font ?? base), ...change };
    // A new typeface leaves the theme's font and the old one's properties.
    if (change.name !== undefined) for (const k of ["scheme", "family", "charset"] as const) delete font[k];
    for (const k of Object.keys(font) as (keyof RunFont)[]) if (font[k] === undefined || font[k] === null) delete font[k];
    return { text: r.text, font, color: "color" in change ? (typeof change.color === "string" ? change.color : undefined) : r.color };
  });
  return tidy([...sliceRuns(runs, 0, from), ...middle, ...sliceRuns(runs, to, runsText(runs).length)]);
}

/** What the core takes: no colors worked out for the screen. */
export const plainRuns = (runs: TextRun[]): TextRun[] => tidy(runs).map(({ text, font }) => (font ? { text, font } : { text }));

/** How a part is drawn in a cell of style `st`: its font replaces the cell's. */
export function runStyle(run: TextRun, st: CellStyle | undefined): CellStyle {
  const f = run.font;
  if (!f) return st ?? {};
  const color = run.color ?? (typeof f.color === "string" ? f.color : undefined);
  return {
    ...st,
    bold: !!f.b,
    italic: !!f.i,
    strike: !!f.strike,
    underline: !!f.u,
    underline_kind: f.u && f.u_kind && f.u_kind !== "single" ? f.u_kind : undefined,
    vert_align: f.vert_align === "superscript" || f.vert_align === "subscript" ? f.vert_align : undefined,
    color,
    font: f.name ?? st?.font,
    size: f.sz ?? st?.size,
  };
}

/** An entry without the apostrophe that keeps it text, which the parts do not
 * have. */
export const unquoted = (input: string, runs: TextRun[] | undefined): string => (input.startsWith("'") && !(runs && runsText(runs).startsWith("'")) ? input.slice(1) : input);
