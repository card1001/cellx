// 웹 페이지·Excel에서 복사한 HTML 표를 읽는다. DOM을 만들지 않고 글자만 훑으므로
// 그림을 받아 오거나 HTML 안의 스크립트가 실행될 길이 없다. 수식은 만들지 않는다.

import type { Locale } from "./i18n";
import type { PasteCell, PasteTable } from "./api";

const MAX_HTML = 20_000_000;
const MAX_CELLS = 200_000;
const MAX_DEPTH = 200;

interface El {
  tag: string;
  attrs: Record<string, string>;
  kids: (El | string)[];
}

const VOID = new Set(["br", "img", "meta", "link", "input", "hr", "col", "area", "base", "embed", "source", "track", "wbr", "param"]);
/** Elements whose content is not markup; only the style sheet is read. */
const RAW = new Set(["script", "style", "textarea", "title", "noscript", "iframe", "xmp"]);
const HIDDEN = new Set(["script", "style", "textarea", "title", "noscript", "iframe", "xmp", "head", "template", "object", "svg", "select"]);
const BLOCK = new Set(["p", "div", "li", "h1", "h2", "h3", "h4", "h5", "h6", "tr", "caption", "pre", "blockquote"]);

const NAMED: Record<string, string> = {
  amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: "\u00a0", won: "₩", yen: "¥", euro: "€", pound: "£", cent: "¢",
  copy: "©", reg: "®", trade: "™", deg: "°", plusmn: "±", times: "×", divide: "÷", middot: "·", bull: "•",
  ndash: "–", mdash: "—", minus: "−", hellip: "…", lsquo: "‘", rsquo: "’", ldquo: "“", rdquo: "”",
};

function decode(s: string): string {
  return s.replace(/&(#x[0-9a-f]+|#\d+|[a-z][a-z0-9]*);/gi, (all, e: string) => {
    if (e[0] !== "#") return NAMED[e] ?? NAMED[e.toLowerCase()] ?? all;
    const n = e[1] === "x" || e[1] === "X" ? parseInt(e.slice(2), 16) : parseInt(e.slice(1), 10);
    return n > 0 && n <= 0x10ffff ? String.fromCodePoint(n) : all;
  });
}

function parse(html: string): { root: El; css: string } {
  const root: El = { tag: "", attrs: {}, kids: [] };
  const stack: El[] = [root];
  let css = "";
  const top = () => stack[stack.length - 1];
  /** Closes the nearest open `tags` element, not looking past `stop`. */
  const close = (tags: string[], stop: string[] = []) => {
    for (let i = stack.length - 1; i > 0; i--) {
      if (tags.includes(stack[i].tag)) {
        stack.length = i;
        return;
      }
      if (stop.includes(stack[i].tag)) return;
    }
  };
  const token = /<!--[\s\S]*?(?:-->|$)|<![^>]*>?|<\?[^>]*>?|<\/([a-zA-Z][^\s/>]*)[^>]*>?|<([a-zA-Z][^\s/>]*)((?:"[^"]*"|'[^']*'|[^'">])*)>?|[^<]+|</g;
  let m: RegExpExecArray | null;
  while ((m = token.exec(html))) {
    if (m[1] !== undefined) close([m[1].toLowerCase()]);
    else if (m[2] !== undefined) {
      const tag = m[2].toLowerCase();
      const attrs: Record<string, string> = Object.create(null);
      for (const a of m[3].matchAll(/([^\s"'=/<>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+)))?/g))
        attrs[a[1].toLowerCase()] ??= decode(a[2] ?? a[3] ?? a[4] ?? "");
      if (RAW.has(tag)) {
        const end = new RegExp(`</${tag}[\\s/>]`, "ig");
        end.lastIndex = token.lastIndex;
        const found = end.exec(html);
        const stop = found ? found.index : html.length;
        if (tag === "style") css += html.slice(token.lastIndex, stop) + "\n";
        const rest = found ? html.indexOf(">", stop) : -1;
        token.lastIndex = rest < 0 ? html.length : rest + 1;
        continue;
      }
      if (tag === "td" || tag === "th") close(["td", "th"], ["tr", "table"]);
      else if (tag === "tr") close(["tr"], ["table"]);
      else if (tag === "tbody" || tag === "thead" || tag === "tfoot") close(["tbody", "thead", "tfoot"], ["table"]);
      else if (tag === "li") close(["li"], ["ul", "ol", "td"]);
      const el: El = { tag, attrs, kids: [] };
      top().kids.push(el);
      if (!VOID.has(tag) && !m[3].endsWith("/") && stack.length < MAX_DEPTH) stack.push(el);
    } else if (!m[0].startsWith("<!") && !m[0].startsWith("<?")) top().kids.push(decode(m[0]));
  }
  return { root, css };
}

type Css = Record<string, string>;

function declarations(text: string): Css {
  const out: Css = Object.create(null);
  // A semicolon inside quotes belongs to the value (number formats).
  for (const d of text.match(/(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|\\.|[^;"'\\])+/g) ?? []) {
    const i = d.indexOf(":");
    if (i > 0) out[d.slice(0, i).trim().toLowerCase()] = d.slice(i + 1).replace(/!important/i, "").trim();
  }
  return out;
}

/** Rules with a simple selector (`td`, `.xl65`, `td.num`), which is what Excel writes. */
function styleSheet(css: string): (el: El) => Css {
  const rules: { tag: string; cls: string; decl: Css }[] = [];
  const clean = css.replace(/<!--|-->|\/\*[\s\S]*?\*\//g, "");
  for (const m of clean.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const decl = declarations(m[2]);
    for (const sel of m[1].split(",")) {
      const s = /^([a-zA-Z][\w-]*)?(?:\.([\w-]+))?$/.exec(sel.trim());
      if (s && (s[1] || s[2]) && rules.length < 5000) rules.push({ tag: (s[1] ?? "").toLowerCase(), cls: s[2] ?? "", decl });
    }
  }
  return (el) => {
    const classes = (el.attrs.class ?? "").split(/\s+/);
    const out: Css = Object.create(null);
    for (const specific of [false, true])
      for (const r of rules)
        if (!!r.cls === specific && (!r.tag || r.tag === el.tag) && (!r.cls || classes.includes(r.cls))) Object.assign(out, r.decl);
    return Object.assign(out, declarations(el.attrs.style ?? ""));
  };
}

const COLORS: Record<string, string> = {
  black: "#000000", white: "#ffffff", red: "#ff0000", lime: "#00ff00", green: "#008000", blue: "#0000ff",
  yellow: "#ffff00", aqua: "#00ffff", cyan: "#00ffff", fuchsia: "#ff00ff", magenta: "#ff00ff", gray: "#808080",
  grey: "#808080", silver: "#c0c0c0", maroon: "#800000", navy: "#000080", olive: "#808000", purple: "#800080",
  teal: "#008080", orange: "#ffa500",
};

export function cssColor(value: string | undefined): string | undefined {
  if (!value) return undefined;
  for (const word of value.toLowerCase().match(/rgba?\([^)]*\)|#[0-9a-f]+|[a-z]+/g) ?? []) {
    if (COLORS[word]) return COLORS[word];
    if (/^#[0-9a-f]{6}$/.test(word)) return word;
    if (/^#[0-9a-f]{3}$/.test(word)) return "#" + [...word.slice(1)].map((c) => c + c).join("");
    if (word.startsWith("rgb")) {
      const n = (word.match(/[\d.]+%?/g) ?? []).map((x) => (x.endsWith("%") ? parseFloat(x) * 2.55 : parseFloat(x)));
      if (n.length < 3 || (n.length > 3 && n[3] === 0)) continue;
      return "#" + n.slice(0, 3).map((x) => Math.min(255, Math.round(x)).toString(16).padStart(2, "0")).join("");
    }
  }
  return undefined;
}

// ---------------------------------------------------------------- values

type Value = Pick<PasteCell, "number" | "boolean" | "date" | "num_fmt">;

const DATE_FORMAT: Record<Locale, string> = {
  "ko-KR": "yyyy-mm-dd",
  "en-US": "m/d/yyyy",
  "ja-JP": "yyyy/m/d",
  "zh-CN": "yyyy/m/d",
  "zh-TW": "yyyy/m/d",
};
const MONTHS = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

function serial(y: number, month: number, d: number): number | null {
  const t = Date.UTC(y, month - 1, d);
  const back = new Date(t);
  if (y < 1900 || y > 9999 || back.getUTCMonth() !== month - 1 || back.getUTCDate() !== d) return null;
  const n = (t - Date.UTC(1899, 11, 30)) / 86_400_000;
  return n > 60 ? n : null; // Excel's calendar has a 1900-02-29 before this.
}

function timeOf(text: string): { fraction: number; format: string } | null {
  const m = /^(?:(오전|오후|午前|午後|上午|下午)\s*)?(\d{1,2}):(\d{2})(?::(\d{2}))?(?:\s*([ap])\.?m\.?)?$/i.exec(text);
  if (!m) return null;
  let h = +m[2];
  const half = m[1] ? (/오후|午後|下午/.test(m[1]) ? "p" : "a") : m[5]?.toLowerCase();
  if (half) {
    if (h < 1 || h > 12) return null;
    h = (h % 12) + (half === "p" ? 12 : 0);
  }
  if (h > 23 || +m[3] > 59 || +(m[4] ?? 0) > 59) return null;
  return { fraction: (h * 3600 + +m[3] * 60 + +(m[4] ?? 0)) / 86_400, format: (m[4] ? "h:mm:ss" : "h:mm") + (half ? " AM/PM" : "") };
}

function dateOf(text: string, locale: Locale): Value | null {
  const month = (name: string) => MONTHS.indexOf(name.slice(0, 3).toLowerCase()) + 1;
  const patterns: [RegExp, (m: RegExpExecArray) => [number, number, number]][] = [
    [/^(\d{4})([-/.]) ?(\d{1,2})\2 ?(\d{1,2})\.?/, (m) => [+m[1], +m[3], +m[4]]],
    [/^(\d{4}) ?[년年] ?(\d{1,2}) ?[월月] ?(\d{1,2}) ?[일日]/, (m) => [+m[1], +m[2], +m[3]]],
  ];
  if (locale === "en-US")
    patterns.push(
      [/^(\d{1,2})([/-])(\d{1,2})\2(\d{4})/, (m) => [+m[4], +m[1], +m[3]]],
      [/^([A-Za-z]{3,9})\.? (\d{1,2}), ?(\d{4})/, (m) => [+m[3], month(m[1]), +m[2]]],
      [/^(\d{1,2})[ -]([A-Za-z]{3,9})\.?[ -](\d{4})/, (m) => [+m[3], month(m[2]), +m[1]]],
    );
  for (const [re, parts] of patterns) {
    const m = re.exec(text);
    if (!m) continue;
    const day = serial(...parts(m));
    if (day === null) return null;
    const rest = text.slice(m[0].length);
    if (!rest) return { number: day, date: true, num_fmt: DATE_FORMAT[locale] };
    const time = /^[ T]/.test(rest) ? timeOf(rest.slice(1).trim()) : null;
    return time ? { number: day + time.fraction, date: true, num_fmt: `${DATE_FORMAT[locale]} ${time.format}` } : null;
  }
  return null;
}

/**
 * What a cell's text means in this locale. All the UI languages write `1,234.5`.
 * Codes with leading zeros and numbers longer than 15 digits stay text.
 */
export function readValue(raw: string, locale: Locale): Value | null {
  const text = raw.replace(/\u00a0/g, " ").trim();
  if (!text || text.length > 40) return null;
  if (/^(true|false)$/i.test(text)) return { boolean: text.toLowerCase() === "true" };
  const date = dateOf(text, locale);
  if (date) return date;
  const time = timeOf(text);
  if (time) return { number: time.fraction, num_fmt: time.format };

  let s = text.replace(/^−/, "-");
  let negative = false;
  if (/^\(.*\)$/.test(s)) {
    negative = true;
    s = s.slice(1, -1).trim();
  }
  if (s.startsWith("-") || s.startsWith("+")) {
    if (negative) return null;
    negative = s.startsWith("-");
    s = s.slice(1);
  }
  const prefix = /^[₩$€£¥] ?/.exec(s)?.[0] ?? "";
  s = s.slice(prefix.length);
  if (!negative && prefix && s.startsWith("-")) {
    negative = true;
    s = s.slice(1);
  }
  const suffix = / ?(원|円|元|%|€)$/.exec(s)?.[0] ?? "";
  s = s.slice(0, s.length - suffix.length);
  if (prefix && suffix) return null;
  const m = /^(\d{1,3}(?:,\d{3})+|\d+)?(\.\d+)?([eE][+-]?\d{1,3})?$/.exec(s);
  if (!m || (!m[1] && !m[2])) return null;
  const whole = (m[1] ?? "").replace(/,/g, "");
  if (/^0\d/.test(whole) || (whole + (m[2] ?? "").slice(1)).replace(/^0+/, "").length > 15) return null;
  let number = Number(whole + (m[2] ?? "") + (m[3] ?? "")) * (negative ? -1 : 1);
  if (!Number.isFinite(number)) return null;
  const decimals = m[2] ? "." + "0".repeat(Math.min(m[2].length - 1, 15)) : "";
  const digits = (m[1]?.includes(",") || prefix || suffix.trim().match(/[원円元€]/) ? "#,##0" : "0") + decimals;
  const unit = suffix.trim();
  let num_fmt: string | undefined;
  if (unit === "%") {
    number /= 100;
    num_fmt = digits + "%";
  } else if (m[3]) num_fmt = "0.00E+00";
  else if (prefix) num_fmt = `"${prefix.trim()}"${digits}`;
  else if (unit) num_fmt = `${digits}"${unit}"`;
  else if (m[1]?.includes(",") || m[2]?.endsWith("0")) num_fmt = digits;
  return { number, num_fmt };
}

/** Excel's `mso-number-format`; "@" means text, undefined General. */
function excelFormat(value: string | undefined, locale: Locale): string | undefined {
  if (!value) return undefined;
  const f = value
    .replace(/^(["'])([\s\S]*)\1$/, "$2")
    .replace(/\\([0-9a-fA-F]{4}) ?|\\([\s\S])/g, (_, hex: string | undefined, c: string) => (hex ? String.fromCharCode(parseInt(hex, 16)) : c));
  const named: Record<string, string> = {
    General: "", "General Date": `${DATE_FORMAT[locale]} h:mm`, "Short Date": DATE_FORMAT[locale], "Long Date": DATE_FORMAT[locale],
    "Medium Date": "d-mmm-yy", "Short Time": "h:mm", "Medium Time": "h:mm AM/PM", "Long Time": "h:mm:ss", Standard: "#,##0.00",
    Fixed: "0.00", Percent: "0.00%", Scientific: "0.00E+00", Currency: "#,##0.00", "Euro Currency": "#,##0.00",
  };
  return (Object.hasOwn(named, f) ? named[f] : f) || undefined;
}

const isDateFormat = (f: string) => /[yd]/i.test(f.replace(/"[^"]*"|\\.|\[[^\]]*\]/g, ""));

// ---------------------------------------------------------------- table

interface Text {
  bold: boolean;
  italic: boolean;
  underline: boolean;
  strike: boolean;
  color?: string;
}

function textStyle(el: El, css: Css, from: Text): Text {
  const t = { ...from };
  if (["b", "strong", "th"].includes(el.tag)) t.bold = true;
  if (["i", "em"].includes(el.tag)) t.italic = true;
  if (["u", "ins"].includes(el.tag)) t.underline = true;
  if (["s", "strike", "del"].includes(el.tag)) t.strike = true;
  const weight = css["font-weight"];
  if (weight) t.bold = /^bold/.test(weight) || Number(weight) >= 600;
  if (css["font-style"]) t.italic = /italic|oblique/.test(css["font-style"]);
  const line = css["text-decoration-line"] ?? css["text-decoration"] ?? css["text-underline-style"];
  if (line) {
    if (/underline|single|double/.test(line)) t.underline = true;
    if (/line-through/.test(line)) t.strike = true;
  }
  if (css["text-line-through"] && css["text-line-through"] !== "none") t.strike = true;
  t.color = cssColor(css.color ?? (el.tag === "font" ? el.attrs.color : undefined)) ?? t.color;
  return t;
}

const PLAIN: Text = { bold: false, italic: false, underline: false, strike: false };

/** Every element named `tag` under `el`, not looking inside one that was found. */
function all(el: El, tag: (t: string) => boolean): El[] {
  return el.kids.flatMap((k) => (typeof k === "string" ? [] : tag(k.tag) ? [k] : all(k, tag)));
}

/** Whether there is anything to read outside `table`. */
function hasTextOutside(el: El, table: El): boolean {
  return el.kids.some((k) =>
    typeof k === "string" ? k.trim() !== "" : k !== table && !HIDDEN.has(k.tag) && hasTextOutside(k, table),
  );
}

/**
 * Plain text that came with HTML but is not pasted as a table: every field that
 * would be entered as a formula gets the apostrophe that keeps it text.
 */
export function textWithoutFormulas(text: string): string {
  // `=…`, and `+…` or `-…` that is not simply a number.
  return text.replace(/(^|[\t\n])(?==[^\t\r\n]|[+-](?![\d.,]*%?(?:[\t\r\n]|$)))/g, "$1'");
}

/**
 * The table of an HTML clipboard, or null when the clipboard is something else
 * (text around the table, a layout table, too large): the plain text is pasted then.
 */
export function readHtmlTable(html: string, locale: Locale): PasteTable | null {
  if (html.length > MAX_HTML || !/<table[\s>]/i.test(html)) return null;
  const { root, css } = parse(html);
  const tables = all(root, (t) => t === "table");
  if (tables.length !== 1 || all(tables[0], (t) => t === "table").length || hasTextOutside(root, tables[0])) return null;
  const table = tables[0];
  const styleOf = styleSheet(css);
  const tableCss = styleOf(table);

  const out: PasteTable = { rows: 0, cols: 0, cells: [], merges: [] };
  const taken = new Set<string>();
  let area = 0;
  let r = 0;
  for (const tr of all(table, (t) => t === "tr")) {
    const rowCss = styleOf(tr);
    if (rowCss.display === "none") continue;
    let c = 0;
    for (const td of tr.kids) {
      if (typeof td === "string" || (td.tag !== "td" && td.tag !== "th")) continue;
      const own = styleOf(td);
      if (own.display === "none") continue;
      while (taken.has(`${r}:${c}`)) c++;
      const w = Math.min(Math.max(parseInt(td.attrs.colspan, 10) || 1, 1), 1000);
      const h = Math.min(Math.max(parseInt(td.attrs.rowspan, 10) || 1, 1), 10_000);
      area += w * h;
      if (area > MAX_CELLS) return null;
      if (w > 1 || h > 1) {
        out.merges.push({ r, c, h, w });
        for (let i = 0; i < h; i++) for (let j = 0; j < w; j++) taken.add(`${r + i}:${c + j}`);
      }

      const base = textStyle(td, own, textStyle(tr, rowCss, textStyle(table, tableCss, PLAIN)));
      let text = "";
      let link: string | undefined;
      let run: Text | null = null;
      const newline = () => {
        if (text && !text.endsWith("\n")) text += "\n";
      };
      const walk = (el: El, style: Text) => {
        for (const k of el.kids) {
          if (typeof k === "string") {
            const piece = k.replace(/[ \t\r\n\f]+/g, " ");
            text += piece;
            // A cell is bold (italic, …) when all of its text is.
            if (piece.trim()) {
              const color: string | undefined = !run ? style.color : run.color === style.color ? run.color : undefined;
              run = {
                bold: (run?.bold ?? true) && style.bold,
                italic: (run?.italic ?? true) && style.italic,
                underline: (run?.underline ?? true) && style.underline,
                strike: (run?.strike ?? true) && style.strike,
                color,
              };
            }
            continue;
          }
          if (k.tag === "br") {
            text += "\n";
            continue;
          }
          const s = styleOf(k);
          if (HIDDEN.has(k.tag) || s.display === "none") continue;
          const href = k.tag === "a" ? k.attrs.href?.trim() : undefined;
          if (href && /^(https?:\/\/|mailto:)/i.test(href)) link ??= href;
          if (BLOCK.has(k.tag)) newline();
          walk(k, textStyle(k, s, style));
          if (BLOCK.has(k.tag)) newline();
        }
      };
      walk(td, base);
      text = text.replace(/ *\n */g, "\n").replace(/^[ \n]+|[ \n]+$/g, "").replace(/\u00a0/g, " ");

      const look: Text = run ?? base;
      const cell: PasteCell = { r, c, text };
      const excel = excelFormat(own["mso-number-format"], locale);
      const xnum = td.attrs["x:num"];
      if (td.attrs["x:bool"] !== undefined) cell.boolean = /true/i.test(td.attrs["x:bool"] || text);
      else if (xnum !== undefined && xnum !== "" && Number.isFinite(Number(xnum))) {
        // Excel gives the stored number beside the formatted text.
        cell.number = Number(xnum);
        cell.num_fmt = excel;
        cell.date = !!excel && isDateFormat(excel);
      } else if (td.attrs["x:str"] === undefined && excel !== "@") {
        Object.assign(cell, readValue(text, locale));
        if (excel && cell.number !== undefined && !cell.date) cell.num_fmt = excel;
      }
      if (excel === "@") cell.num_fmt = "@";
      if (look.bold) cell.bold = true;
      if (look.italic) cell.italic = true;
      // A browser underlines links by itself; the paste gives them the link look.
      if (look.underline) cell.underline = true;
      if (look.strike) cell.strike = true;
      if (look.color && look.color !== "#000000") cell.color = look.color;
      const fill = cssColor(own["background-color"] ?? own.background ?? td.attrs.bgcolor ?? rowCss["background-color"] ?? rowCss.background ?? tr.attrs.bgcolor);
      if (fill && fill !== "#ffffff") cell.fill = fill;
      const align = (own["text-align"] ?? td.attrs.align ?? rowCss["text-align"] ?? tr.attrs.align ?? "").toLowerCase();
      // Numbers and dates are on the right by themselves.
      if ((align === "left" || align === "center" || align === "right") && !(align === "right" && cell.number !== undefined)) cell.align = align;
      if (text.includes("\n")) cell.wrap = true;
      if (link) cell.link = link;
      out.cells.push(cell);
      out.cols = Math.max(out.cols, c + w);
      out.rows = Math.max(out.rows, r + h);
      c += w;
    }
    r++;
    out.rows = Math.max(out.rows, r);
    if (out.rows * out.cols > MAX_CELLS) return null;
  }
  return out.cells.length ? out : null;
}
