/** 셀 내용 자동 완성 (AutoComplete): what to suggest while typing into a cell. */

export interface Completion {
  /** What the user typed. */
  typed: string;
  /** The text of the column that starts with it. */
  entry: string;
  /** What the editor holds: with the rest of the entry, or (while an IME
   * may be composing) only what was typed and the entry shown beside it. */
  shown: string;
}

/** Letters that an IME composes. Nothing is added after one, because the next
 * key may still belong to it (or start the next syllable). */
const IME_LETTER = /[\u1100-\u11ff\u3040-\u30ff\u3130-\u318f\u3400-\u9fff\ua960-\ua97f\uac00-\ud7ff]$/;

/** The one entry that starts with `typed`, ignoring case. */
export function suggest(entries: string[], typed: string): string | null {
  // Formulas, numbers and dates are never completed.
  if (!typed || typed.startsWith("=") || typed.includes("\n") || /^[\d\s.,:/+\-%]+$/.test(typed)) return null;
  const low = typed.toLowerCase();
  const found = entries.filter((e) => e.toLowerCase().startsWith(low));
  // Already just as the entry has it: nothing to complete.
  return found.length === 1 && found[0] !== typed ? found[0] : null;
}

export function complete(entries: string[], typed: string, composing: boolean): { text: string; complete?: Completion } {
  const entry = suggest(entries, typed);
  if (entry === null) return { text: typed, complete: undefined };
  const shown = !composing && !IME_LETTER.test(typed) ? typed + entry.slice(typed.length) : typed;
  return { text: shown, complete: { typed, entry, shown } };
}

/** What an entry writes: the suggestion, unless the text changed since. */
export function accepted(s: { text: string; complete?: Completion }): string {
  return s.complete && s.text === s.complete.shown ? s.complete.entry : s.text;
}

/** Whether a change of the editor is typing at the end (not deleting or pasting). */
export function isTyping(before: string, text: string, caret: number, inputType?: string): boolean {
  if (caret !== text.length || text === before || text.length < before.length) return false;
  return !inputType || (inputType.startsWith("insert") && !/Paste|Drop/.test(inputType));
}
