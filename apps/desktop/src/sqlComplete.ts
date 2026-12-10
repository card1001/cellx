// Completion for the SQL editor (docs/design/sql-editor.md 5). Pure and
// computed on screen only: data sheet names and columns come from the
// TableInfo list the app already has, function names from `sql_functions`.

export interface CompletionTable {
  name: string;
  columns: { name: string; sql_type?: string }[];
}

export type CompletionKind = "table" | "column" | "function" | "keyword";

export interface CompletionItem {
  label: string;
  /** Text put in place of the word being typed. */
  insert: string;
  kind: CompletionKind;
  /** Column type or the tables a column comes from. */
  detail?: string;
}

export interface Completion {
  /** The word being typed, `from`..`to`, is replaced by the chosen item. */
  from: number;
  to: number;
  prefix: string;
  /** What decided the list: after `name.`, after FROM/JOIN, or anywhere. */
  context: "member" | "table" | "general";
  items: CompletionItem[];
}

export interface CompletionSource {
  tables: CompletionTable[];
  functions: string[];
  /** Tables shown first after FROM (the pipeline SQL step's `input`). */
  leading?: CompletionTable[];
}

export const SQL_KEYWORDS = [
  "SELECT", "FROM", "WHERE", "GROUP", "BY", "ORDER", "HAVING", "LIMIT", "OFFSET", "JOIN", "LEFT", "RIGHT",
  "INNER", "FULL", "OUTER", "CROSS", "ON", "USING", "AS", "AND", "OR", "NOT", "IN", "IS", "NULL", "LIKE",
  "ILIKE", "BETWEEN", "CASE", "WHEN", "THEN", "ELSE", "END", "DISTINCT", "WITH", "UNION", "ALL", "EXCEPT",
  "INTERSECT", "QUALIFY", "OVER", "PARTITION", "ASC", "DESC", "NULLS", "FIRST", "LAST", "CAST", "TRUE",
  "FALSE", "WINDOW", "EXCLUDE", "ROWS", "RANGE", "PRECEDING", "FOLLOWING", "UNBOUNDED", "CURRENT", "ROW",
  "VALUES", "INTERVAL", "FILTER", "PIVOT", "UNPIVOT",
];

/** Window functions, which DuckDB's function list may not name. */
const WINDOW_FUNCTIONS = [
  "row_number", "rank", "dense_rank", "percent_rank", "cume_dist", "ntile", "lag", "lead", "first_value",
  "last_value", "nth_value",
];

const KEYWORD_SET = new Set(SQL_KEYWORDS);
const MAX_ITEMS = 50;
const WORD_CHAR = /[A-Za-z0-9_가-힣]/;
const BARE_NAME = /^[A-Za-z_가-힣][A-Za-z0-9_가-힣]*$/;

/** A name as SQL text: bare when it can be, otherwise double-quoted. */
export function quoteName(name: string): string {
  if (BARE_NAME.test(name) && !KEYWORD_SET.has(name.toUpperCase())) return name;
  return `"${name.replace(/"/g, '""')}"`;
}

type TokenKind = "word" | "quoted" | "string" | "comment" | "number" | "punct" | "space";
interface Token {
  kind: TokenKind;
  text: string;
  start: number;
  end: number;
  /** A string, comment or quoted name not closed before the end of the text. */
  open?: boolean;
}

export function tokenize(text: string): Token[] {
  const tokens: Token[] = [];
  let i = 0;
  const push = (kind: TokenKind, start: number, end: number, open = false) =>
    tokens.push({ kind, text: text.slice(start, end), start, end, open });
  while (i < text.length) {
    const c = text[i];
    const start = i;
    if (/\s/.test(c)) {
      while (i < text.length && /\s/.test(text[i])) i++;
      push("space", start, i);
    } else if (c === "-" && text[i + 1] === "-") {
      const nl = text.indexOf("\n", i);
      i = nl < 0 ? text.length : nl;
      push("comment", start, i, nl < 0);
    } else if (c === "/" && text[i + 1] === "*") {
      const close = text.indexOf("*/", i + 2);
      i = close < 0 ? text.length : close + 2;
      push("comment", start, i, close < 0);
    } else if (c === "'" || c === '"') {
      // A doubled quote is the quote character itself.
      i++;
      let closed = false;
      while (i < text.length) {
        if (text[i] === c) {
          if (text[i + 1] === c) {
            i += 2;
            continue;
          }
          i++;
          closed = true;
          break;
        }
        i++;
      }
      push(c === "'" ? "string" : "quoted", start, i, !closed);
    } else if (/[0-9]/.test(c)) {
      while (i < text.length && /[0-9.eE]/.test(text[i])) i++;
      push("number", start, i);
    } else if (WORD_CHAR.test(c)) {
      while (i < text.length && WORD_CHAR.test(text[i])) i++;
      push("word", start, i);
    } else {
      i++;
      push("punct", start, i);
    }
  }
  return tokens;
}

/** The name a word or quoted-name token stands for. */
function nameOf(token: Token | undefined): string | null {
  if (!token) return null;
  if (token.kind === "word") return token.text;
  if (token.kind === "quoted" && !token.open) return token.text.slice(1, -1).replace(/""/g, '"');
  return null;
}

const isKeyword = (token: Token | undefined, ...words: string[]) =>
  token?.kind === "word" && words.includes(token.text.toUpperCase());

interface StatementNames {
  /** Alias or table name (lower case) → table name as written. */
  aliases: Map<string, string>;
  /** Tables in FROM and JOIN, in order. */
  referenced: string[];
  /** CTE names defined with `name AS (`. */
  ctes: string[];
}

/** The tables, aliases and CTE names a statement mentions. */
export function statementNames(tokens: Token[]): StatementNames {
  const sig = tokens.filter((t) => t.kind !== "space" && t.kind !== "comment");
  const aliases = new Map<string, string>();
  const referenced: string[] = [];
  const ctes: string[] = [];
  for (let i = 0; i < sig.length; i++) {
    const t = sig[i];
    // `WITH a AS (` and `, b AS (`
    if (isKeyword(sig[i + 1], "AS") && sig[i + 2]?.text === "(" && (isKeyword(sig[i - 1], "WITH", "RECURSIVE") || sig[i - 1]?.text === ",")) {
      const name = nameOf(t);
      if (name && !ctes.includes(name)) ctes.push(name);
    }
    if (!isKeyword(t, "FROM", "JOIN")) continue;
    let j = i + 1;
    for (;;) {
      const name = nameOf(sig[j]);
      if (!name || (sig[j].kind === "word" && KEYWORD_SET.has(name.toUpperCase()))) break;
      // Skip `schema.table`: only plain data sheet names are read.
      j++;
      if (!referenced.includes(name)) referenced.push(name);
      aliases.set(name.toLowerCase(), name);
      if (isKeyword(sig[j], "AS")) j++;
      const alias = nameOf(sig[j]);
      if (alias && !(sig[j].kind === "word" && KEYWORD_SET.has(alias.toUpperCase()))) {
        aliases.set(alias.toLowerCase(), name);
        j++;
      }
      if (sig[j]?.text !== "," || !isKeyword(t, "FROM")) break;
      j++;
    }
  }
  return { aliases, referenced, ctes };
}

function findTable(tables: CompletionTable[], name: string): CompletionTable | undefined {
  const lower = name.toLowerCase();
  return tables.find((t) => t.name.toLowerCase() === lower);
}

/** Completion at `cursor` in `text`, or null where nothing is suggested. */
export function complete(text: string, cursor: number, source: CompletionSource): Completion | null {
  const tokens = tokenize(text);
  const at = tokens.find((t) => t.start < cursor && cursor <= t.end && t.kind !== "space");
  if (at && (at.kind === "string" || at.kind === "comment" || at.kind === "quoted")) {
    // Inside (or right after an unclosed) string, comment or quoted name.
    if (at.open || cursor < at.end || at.kind === "comment") return null;
  }
  let from = cursor;
  while (from > 0 && WORD_CHAR.test(text[from - 1])) from--;
  let to = cursor;
  while (to < text.length && WORD_CHAR.test(text[to])) to++;
  const prefix = text.slice(from, cursor);
  if (/^[0-9]/.test(prefix)) return null;
  const before = tokens.filter((t) => t.end <= from && t.kind !== "space" && t.kind !== "comment");
  const prev = before[before.length - 1];
  const all = [...(source.leading ?? []), ...source.tables];
  const names = statementNames(tokens);
  const lower = prefix.toLowerCase();
  const matches = (label: string) => label.toLowerCase().startsWith(lower);
  const result = (context: Completion["context"], items: CompletionItem[]): Completion | null =>
    items.length ? { from, to, prefix, context, items: items.slice(0, MAX_ITEMS) } : null;

  const columnItems = (tables: CompletionTable[]): CompletionItem[] => {
    const byName = new Map<string, CompletionItem>();
    for (const table of tables) {
      for (const column of table.columns) {
        if (column.name === "_rid" || !matches(column.name)) continue;
        const seen = byName.get(column.name);
        if (seen) seen.detail = `${seen.detail}, ${table.name}`;
        else byName.set(column.name, { label: column.name, insert: quoteName(column.name), kind: "column", detail: table.name });
      }
    }
    return [...byName.values()];
  };

  if (prev?.text === "." && before.length >= 2) {
    const qualifier = nameOf(before[before.length - 2]);
    if (!qualifier) return null;
    const tableName = names.aliases.get(qualifier.toLowerCase()) ?? qualifier;
    const table = findTable(all, tableName);
    return table ? result("member", columnItems([table]).map((item) => ({ ...item, detail: table.columns.find((c) => c.name === item.label)?.sql_type }))) : null;
  }

  if (isKeyword(prev, "FROM", "JOIN") || (prev?.text === "," && fromListContinues(before))) {
    const seen = new Set<string>();
    const items: CompletionItem[] = [];
    for (const name of [...names.ctes, ...all.map((t) => t.name)]) {
      const key = name.toLowerCase();
      if (seen.has(key) || !matches(name)) continue;
      seen.add(key);
      items.push({ label: name, insert: quoteName(name), kind: "table", detail: findTable(all, name) ? undefined : "WITH" });
    }
    return result("table", items);
  }

  const used = names.referenced.map((n) => findTable(all, n)).filter((t): t is CompletionTable => !!t);
  const functions = [...new Set([...source.functions, ...WINDOW_FUNCTIONS])]
    .filter(matches)
    .sort()
    .map((f): CompletionItem => ({ label: f, insert: `${f}(`, kind: "function" }));
  const keywords = SQL_KEYWORDS.filter(matches).map((k): CompletionItem => ({ label: k, insert: k, kind: "keyword" }));
  // Columns first, then (with a typed prefix) keywords, then functions:
  // keywords are few and short, functions number in the hundreds.
  return result("general", [...columnItems(used), ...(prefix ? keywords : []), ...functions, ...(prefix ? [] : keywords)]);
}

/** Whether the `,` ending `before` continues a `FROM a, b` list. */
function fromListContinues(before: Token[]): boolean {
  for (let i = before.length - 2; i >= 0; i--) {
    const t = before[i];
    if (isKeyword(t, "FROM")) return true;
    if (t.kind === "word" && KEYWORD_SET.has(t.text.toUpperCase()) && !isKeyword(t, "AS")) return false;
    if (t.kind === "word" || t.kind === "quoted" || t.text === ",") continue;
    return false;
  }
  return false;
}

/** The 1-based line a DuckDB error points at (`LINE n:`), if any. */
export function errorLine(message: string): number | null {
  const m = /\bLINE (\d+):/.exec(message);
  return m ? Number(m[1]) : null;
}

/** Start and end offsets of 1-based line `line` in `text`. */
export function lineRange(text: string, line: number): [number, number] | null {
  const lines = text.split("\n");
  if (line < 1 || line > lines.length) return null;
  const start = lines.slice(0, line - 1).reduce((n, l) => n + l.length + 1, 0);
  return [start, start + lines[line - 1].length];
}

/** Recent SQL texts, newest first, without repeats, at most `max`. */
export function pushHistory(history: string[], sql: string, max = 20): string[] {
  const text = sql.trim();
  if (!text) return history;
  return [text, ...history.filter((h) => h !== text)].slice(0, max);
}
