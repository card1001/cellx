// Colours for the SQL editor. The result is painted in a <pre> behind the
// textarea, one HTML string per line so that only the lines that change are
// put in the page again.

import { SQL_KEYWORDS, tokenize } from "./sqlComplete";

const KEYWORDS = new Set(SQL_KEYWORDS);

const escapeHtml = (text: string) =>
  /[&<>]/.test(text) ? text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;") : text;

/** The statement's lines as HTML; a comment or string over several lines is coloured on each. */
export function highlightLines(sql: string): string[] {
  const lines = [""];
  for (const token of tokenize(sql)) {
    let kind: string | null = null;
    if (token.kind === "word") kind = KEYWORDS.has(token.text.toUpperCase()) ? "keyword" : "name";
    else if (token.kind === "quoted") kind = "name";
    else if (token.kind === "string" || token.kind === "number" || token.kind === "comment") kind = token.kind;
    token.text.split("\n").forEach((part, i) => {
      if (i > 0) lines.push("");
      if (!part) return;
      const html = escapeHtml(part);
      lines[lines.length - 1] += kind ? `<span class="sql-hl-${kind}">${html}</span>` : html;
    });
  }
  return lines;
}
