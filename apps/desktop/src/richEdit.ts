/** Which letter format a style change of the ribbon means while letters are
 * picked in the cell editor. */
import type { RunFont, TextRun } from "./api";
import { toggleRuns, type RichToggle } from "./components/RichTextDialog";
import { formatRuns } from "./richRuns";

const TOGGLES: Record<string, RichToggle> = { "font.b": "b", "font.i": "i", "font.u": "u", "font.strike": "strike" };

/** The parts after the change, or null when it is not about letters. */
export function styleRuns(runs: TextRun[], from: number, to: number, path: string, value: string, base: RunFont): TextRun[] | null {
  if (from >= to) return path in TOGGLES || path === "font" ? runs : null;
  if (path in TOGGLES) return toggleRuns(runs, from, to, TOGGLES[path], base);
  if (path === "font.color") return formatRuns(runs, from, to, { color: value || undefined }, base);
  if (path === "font.name") return formatRuns(runs, from, to, { name: value }, base);
  if (path === "font.size") return formatRuns(runs, from, to, { sz: Number(value) }, base);
  return path === "font" ? runs : null;
}

/** Only text has formatted letters: not formulas, numbers or booleans. */
export function hasLetters(text: string): boolean {
  const t = text.trim();
  return t !== "" && !text.startsWith("=") && !/^(true|false)$/i.test(t) && !(t !== "" && Number.isFinite(Number(t.replace(/,/g, ""))));
}
