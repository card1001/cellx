// Printing like Excel's 파일 → 인쇄: settings with a page preview, Excel's page breaks
// (automatic and manual, down then over), print titles, page numbers and charts.
// The system print dialog also saves PDF.
import { tr, formatLocaleDate, formatLocaleTime, getActiveLocale } from "../i18n";
import { Fragment, useId, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import type { CellStyle, CellView, Chart, ChartData, PageMargins, PageSetup, Picture, Shape, SlicerView, SparklineView } from "../api";
import { fontCss } from "../grid/Grid";
import { CfMarks, hidesValue } from "../cfMarks";
import { specialFillCss } from "../grid/cellFill";
import { needsLayout } from "../grid/cellText";
import { hasCellDrawing, PrintCellDrawing } from "./PrintCell";
import { fittedText, rowOverflow, SpillText } from "./printSpill";
import type { Merge } from "../grid/sources";
import { Modal } from "./Dialogs";
import { axis, band, PageObjects } from "./printObjects";
import { columnName, formatTitleCols, formatTitleRows, parseTitleCols, parseTitleRows, repeating, type Span } from "./printTitles";

export interface PrintJob {
  title: string;
  /** File name, for &F in headers and footers. */
  file: string;
  r0: number;
  c0: number;
  r1: number;
  c1: number;
  /** Sizes of every row/column from 1 (for title rows outside the range). */
  colWidth(c: number): number;
  rowHeight(r: number): number;
  cells: Map<string, CellView>;
  merges: Merge[];
  font: [string, number];
  charts: { chart: Chart; data: ChartData }[];
  /** Pictures with their image data. */
  pictures: { picture: Picture; url: string; /** A linked picture's live contents. */ face?: React.ReactNode }[];
  shapes?: Shape[];
  /** Slicers and timelines; `firstRow`/`timelineAt` are how far they are scrolled. */
  slicers?: (SlicerView & { firstRow?: number; timelineAt?: number })[];
  sparklines?: SparklineView[];
}

/** An object with 「개체 인쇄」 switched. */
export function togglePrint<T extends { anchor: Chart["anchor"] }>(o: T): T {
  return { ...o, anchor: { ...o.anchor, no_print: !o.anchor.no_print } };
}

/** Excel's paper sizes (paperSize code → name, width and height in inches, portrait). */
export const PAPERS: [number, string, number, number][] = [
  [9, "A4", 210 / 25.4, 297 / 25.4],
  [8, "A3", 297 / 25.4, 420 / 25.4],
  [11, "A5", 148 / 25.4, 210 / 25.4],
  [12, "B4", 250 / 25.4, 353 / 25.4],
  [13, "B5", 176 / 25.4, 250 / 25.4],
  [1, "Letter", 8.5, 11],
  [5, "Legal", 8.5, 14],
];

/** Excel's margin presets (보통, 넓게, 좁게), in inches. */
export const MARGIN_PRESETS: [string, PageMargins][] = [
  ["보통", { left: 0.7, right: 0.7, top: 0.75, bottom: 0.75, header: 0.3, footer: 0.3 }],
  ["넓게", { left: 1, right: 1, top: 1, bottom: 1, header: 0.5, footer: 0.5 }],
  ["좁게", { left: 0.25, right: 0.25, top: 0.75, bottom: 0.75, header: 0.3, footer: 0.3 }],
];

const MARGIN_FIELDS: [keyof PageMargins, string][] = [
  ["top", "위쪽"],
  ["bottom", "아래쪽"],
  ["left", "왼쪽"],
  ["right", "오른쪽"],
  ["header", "머리글"],
  ["footer", "바닥글"],
];

/** The paper in inches (oriented), A4 for an unknown code. */
export function paperInches(setup: Pick<PageSetup, "landscape" | "paper_size">): { w: number; h: number } {
  const p = PAPERS.find((x) => x[0] === (setup.paper_size ?? 9)) ?? PAPERS[0];
  return setup.landscape ? { w: p[3], h: p[2] } : { w: p[2], h: p[3] };
}

export function pageMargins(setup: Pick<PageSetup, "margins">): PageMargins {
  return setup.margins ?? MARGIN_PRESETS[0][1];
}

/** Printable area at 96 dpi: the paper less its margins (A4 at 「보통」 is 659 × 979). */
export function pageSize(setup: Pick<PageSetup, "landscape" | "paper_size" | "margins">): { w: number; h: number } {
  const p = paperInches(setup);
  const m = pageMargins(setup);
  return { w: Math.max(96, Math.round((p.w - m.left - m.right) * 96)), h: Math.max(96, Math.round((p.h - m.top - m.bottom) * 96)) };
}

/** The whole paper at 96 dpi; a printed page is drawn at this size with its margins inside. */
export function paperSize(setup: Pick<PageSetup, "landscape" | "paper_size">): { w: number; h: number } {
  const p = paperInches(setup);
  return { w: Math.round(p.w * 96), h: Math.round(p.h * 96) };
}

/** Height of one header or footer line at 96 dpi. */
const HF_LINE = 16;

/**
 * Where the header and footer print, as Excel does: the header's top sits the
 * header margin below the paper's top edge and the footer's bottom the footer
 * margin above its bottom edge, both inside the top and bottom margins. The
 * body only gives up room (`top`/`bottom` reserve) when a margin is too small
 * to hold its line, so the text never overlaps the cells.
 */
export function headerFooterLayout(setup: PageSetup): { header: number; footer: number; topReserve: number; bottomReserve: number } {
  const m = pageMargins(setup);
  const header = Math.round(m.header * 96);
  const footer = Math.round(m.footer * 96);
  const any = (...parts: (string[] | false | undefined)[]) => parts.some((p) => !!p && p.some((x) => x));
  const hasHeader = any(setup.header, setup.different_first && setup.first_header, setup.different_odd_even && setup.even_header);
  const hasFooter = any(effectiveFooter(setup), setup.different_first && setup.first_footer, setup.different_odd_even && setup.even_footer);
  return {
    header,
    footer,
    topReserve: hasHeader ? Math.max(0, header + HF_LINE - Math.round(m.top * 96)) : 0,
    bottomReserve: hasFooter ? Math.max(0, footer + HF_LINE - Math.round(m.bottom * 96)) : 0,
  };
}

export interface Pagination {
  scale: number;
  rowPages: [number, number][];
  colPages: [number, number][];
  /** (row page, column page) in printing order: down, then over. */
  order: [number, number][];
  /** 인쇄 제목 repeated above each row page and left of each column page. */
  titleRows: (Span | null)[];
  titleCols: (Span | null)[];
}

function split(from: number, to: number, size: (i: number) => number, avail: (start: number) => number, breaks: number[]): [number, number][] {
  const out: [number, number][] = [];
  let start = from;
  let used = 0;
  for (let i = from; i <= to; i++) {
    const s = size(i);
    const forced = i > start && breaks.includes(i);
    if (i > start && (forced || used + s > avail(start) + 1e-6)) {
      out.push([start, i - 1]);
      start = i;
      used = 0;
    }
    used += s;
  }
  out.push([start, to]);
  return out;
}

/** The footer as printed: 「페이지 번호」 stands for a centered "&P / &N" when no footer is set. */
export function effectiveFooter(setup: PageSetup): [string, string, string] {
  const f = setup.footer ?? ["", "", ""];
  return setup.page_numbers && f.every((x) => !x) ? ["", "&P / &N", ""] : f;
}

/** The number printed on the page at `index` (0-based) of the sheet. */
export function pageNumber(setup: PageSetup, index: number): number {
  return (setup.first_page_number ?? 1) + index;
}

/** The header and footer of the page at `index`: the first page's and even pages' own when set. */
export function pageTexts(setup: PageSetup, index: number): { header: [string, string, string]; footer: [string, string, string] } {
  const none: [string, string, string] = ["", "", ""];
  if (setup.different_first && index === 0) return { header: setup.first_header ?? none, footer: setup.first_footer ?? none };
  if (setup.different_odd_even && pageNumber(setup, index) % 2 === 0) return { header: setup.even_header ?? none, footer: setup.even_footer ?? none };
  return { header: setup.header ?? none, footer: effectiveFooter(setup) };
}

/** 자동 맞춤 as [pages wide, pages tall], 0 meaning automatic; null when not fitting. */
export function fitPages(setup: Pick<PageSetup, "fit" | "fit_pages">): [number, number] | null {
  if (setup.fit === "None") return null;
  return setup.fit_pages ?? (setup.fit === "Width" ? [1, 0] : [1, 1]);
}

/** The fit settings for a number of pages wide and tall (0 is automatic). */
export function withFitPages(setup: PageSetup, wide: number, tall: number): PageSetup {
  const fit = wide === 1 && tall === 0 ? "Width" : "Page";
  return { ...setup, fit, fit_pages: wide === 1 && (tall === 0 || tall === 1) ? null : [wide, tall] };
}

/** A header or footer part with its codes filled in (&P, &N, &D, &T, &F, &A, &&). */
export function renderHeaderFooter(part: string, page: number, pages: number, file: string, sheet: string): string {
  const now = new Date();
  const locale = getActiveLocale();
  const date = formatLocaleDate(now, locale);
  const time = formatLocaleTime(now, locale);
  return part.replace(/&([PNDTFA&])/g, (_, c: string) =>
    c === "P" ? String(page) : c === "N" ? String(pages) : c === "D" ? date : c === "T" ? time : c === "F" ? file : c === "A" ? sheet : "&",
  );
}

export function paginate(job: PrintJob, setup: PageSetup): Pagination {
  const page = pageSize(setup);
  const headW = setup.headings ? 40 : 0;
  const headH = setup.headings ? 20 : 0;
  const repeatRows = repeating(setup.title_rows, job.rowHeight);
  const repeatCols = repeating(setup.title_cols, job.colWidth);
  // Titles outside the range print on the first page too, so fitting counts them.
  let totalW = headW + repeatCols(job.c0, Infinity).length;
  for (let c = job.c0; c <= job.c1; c++) totalW += job.colWidth(c);
  let totalH = headH + repeatRows(job.r0, Infinity).length;
  for (let r = job.r0; r <= job.r1; r++) totalH += job.rowHeight(r);
  // The header and footer print in the margins; only text that does not fit there takes body room.
  const hf = headerFooterLayout(setup);
  const footer = hf.topReserve + hf.bottomReserve;
  const fit = fitPages(setup);
  let scale = fit
    ? Math.min(1, fit[0] ? (fit[0] * page.w) / totalW : 1, fit[1] ? (fit[1] * (page.h - footer)) / totalH : 1)
    : Math.min(4, Math.max(0.1, (setup.scale ?? 100) / 100));
  // Titles repeat on every page that starts after them and take their room there.
  const rowRoom = () => (page.h - footer) / scale - headH;
  const colRoom = () => page.w / scale - headW;
  const splitRows = (breaks: number[]) => split(job.r0, job.r1, job.rowHeight, (start) => rowRoom() - repeatRows(start, rowRoom()).length, breaks);
  const splitCols = (breaks: number[]) => split(job.c0, job.c1, job.colWidth, (start) => colRoom() - repeatCols(start, colRoom()).length, breaks);
  // Several pages break between whole rows and columns, so shrink until they fit.
  if (fit && (fit[0] > 1 || fit[1] > 1)) {
    while (scale > 0.1 && ((fit[0] && splitCols([]).length > fit[0]) || (fit[1] && splitRows([]).length > fit[1]))) scale = Math.max(0.1, scale - 0.005);
  }
  const rowPages = splitRows(setup.row_breaks);
  const colPages = splitCols(setup.col_breaks);
  const order: [number, number][] = [];
  if (setup.over_then_down) {
    for (let rp = 0; rp < rowPages.length; rp++) for (let cp = 0; cp < colPages.length; cp++) order.push([rp, cp]);
  } else {
    for (let cp = 0; cp < colPages.length; cp++) for (let rp = 0; rp < rowPages.length; rp++) order.push([rp, cp]);
  }
  const titleRows = rowPages.map((p) => repeatRows(p[0], rowRoom()).lines);
  const titleCols = colPages.map((p) => repeatCols(p[0], colRoom()).lines);
  return { scale, rowPages, colPages, order, titleRows, titleCols };
}

function cellCss(st: CellStyle | undefined, numeric: boolean, font: [string, number], grid: boolean, size: [number, number]): React.CSSProperties {
  const b = (x?: { style: string; color: string }) =>
    x
      ? `${x.style.startsWith("medium") ? 2 : x.style === "thick" || x.style === "double" ? 3 : 1}px ${x.style === "double" ? "double" : x.style === "dotted" || x.style === "hair" ? "dotted" : x.style.includes("dash") ? "dashed" : "solid"} ${x.color}`
      : grid
        ? "1px solid #c8c8c8"
        : undefined;
  return {
    font: fontCss(st, font, 1),
    color: st?.color,
    background: (st && specialFillCss(st, size[0], size[1])) ?? st?.fill,
    textAlign: (st?.align === "left" || st?.align === "right" || st?.align === "center" ? st.align : numeric ? "right" : "left") as React.CSSProperties["textAlign"],
    whiteSpace: st?.wrap ? "pre-wrap" : "pre",
    borderTop: b(st?.border_top),
    borderRight: b(st?.border_right),
    borderBottom: b(st?.border_bottom),
    borderLeft: b(st?.border_left),
  };
}

/**
 * A cell's text, out of the table's flow: a font taller than its row is cut, as
 * in Excel, instead of stretching the row and pushing the page's last rows out.
 */
function CellText(props: { style?: CellStyle; children: string }) {
  if (!props.children) return null;
  const st = props.style;
  return (
    <div className="print-cell" style={{ alignItems: st?.valign === "top" ? "flex-start" : st?.valign === "center" ? "center" : "flex-end" }}>
      <span style={{ textDecoration: [st?.underline ? "underline" : "", st?.strike ? "line-through" : ""].join(" ").trim() || undefined }}>
        {props.children}
      </span>
    </div>
  );
}

/** A cell's data bar and icons, behind its text. */
function CellMarks(props: { style: CellStyle; w: number; h: number; family: string }) {
  // Several sheets can be in one print: a cell's address is not unique.
  const id = useId();
  return (
    <svg className="print-marks" width={props.w} height={props.h}>
      <CfMarks style={props.style} x={0} y={0} w={props.w} h={props.h} id={id} family={props.family} />
    </svg>
  );
}

/**
 * The merged cells as one page shows them: only the rows and columns it draws,
 * keyed by the first of those (`r`/`c` stay the merge's own top left).
 */
function pageMerges(merges: Merge[], rows: number[], cols: number[]) {
  const covered = new Set<string>();
  const spans = new Map<string, { r: number; c: number; rows: number; cols: number }>();
  const outside = (list: number[], from: number, n: number) => !list.length || from > list[list.length - 1] || from + n <= Math.min(list[0], list[list.length - 1]);
  for (const m of merges) {
    if (outside(rows, m.r, m.h) || outside(cols, m.c, m.w)) continue;
    const rs = rows.filter((r) => r >= m.r && r < m.r + m.h);
    const cs = cols.filter((c) => c >= m.c && c < m.c + m.w);
    if (!rs.length || !cs.length) continue;
    for (const r of rs) for (const c of cs) if (r !== rs[0] || c !== cs[0]) covered.add(`${r}:${c}`);
    spans.set(`${rs[0]}:${cs[0]}`, { r: m.r, c: m.c, rows: rs.length, cols: cs.length });
  }
  return { covered, spans };
}

/** The size of the part of a merge that the page draws from line `at` on. */
function cellSpan(count: number, drawn: number[], size: (i: number) => number, at: number): number {
  const from = drawn.indexOf(at);
  return drawn.slice(from, from + count).reduce((n, i) => n + size(i), 0);
}

/** The width of a cell and of the empty cells after it that its text is
 * centered across (선택 영역의 가운데로). */
function centerSpan(job: PrintJob, r: number, c: number, cols: number[]): number | undefined {
  const own = job.cells.get(`${r}:${c}`);
  if (own?.style?.align !== "centerContinuous" || !own.text) return undefined;
  let w = job.colWidth(c);
  for (const next of cols.slice(cols.indexOf(c) + 1)) {
    const cell = job.cells.get(`${r}:${next}`);
    if (cell?.text || cell?.style?.align !== "centerContinuous") break;
    w += job.colWidth(next);
  }
  return w;
}

/** One printed page. */
export function PageView(props: { job: PrintJob; setup: PageSetup; pag: Pagination; index: number; pages?: number; pageName?: string }) {
  const { job, setup, pag } = props;
  const [rp, cp] = pag.order[props.index];
  const [ra, rb] = pag.rowPages[rp];
  const [ca, cb] = pag.colPages[cp];
  const page = pageSize(setup);
  const paper = paperSize(setup);
  const m = pageMargins(setup);
  const px = (inches: number) => Math.round(inches * 96);
  const hf = headerFooterLayout(setup);
  const { header, footer } = pageTexts(setup, props.index);
  const number = pageNumber(setup, props.index);
  const lines = (from: number, to: number, size: (i: number) => number) => Array.from({ length: to - from + 1 }, (_, i) => from + i).filter((i) => size(i) > 0);
  const titleR = pag.titleRows[rp];
  const titleC = pag.titleCols[cp];
  const rowsToDraw = [...(titleR ? lines(titleR[0], titleR[1], job.rowHeight) : []), ...lines(ra, rb, job.rowHeight)];
  const colsToDraw = [...(titleC ? lines(titleC[0], titleC[1], job.colWidth) : []), ...lines(ca, cb, job.colWidth)];
  const { covered, spans } = pageMerges(job.merges, rowsToDraw, colsToDraw);
  // Text runs over neighbours within the title columns and within the page's own.
  const segments = [...(titleC ? [{ a: titleC[0], b: titleC[1], cols: lines(titleC[0], titleC[1], job.colWidth) }] : []), { a: ca, b: cb, cols: lines(ca, cb, job.colWidth) }];
  const headW = setup.headings ? 40 : 0;
  const headH = setup.headings ? 20 : 0;
  const width = colsToDraw.reduce((a, c) => a + job.colWidth(c), headW);
  let titleH = 0;
  if (titleR) for (let r = titleR[0]; r <= titleR[1]; r++) titleH += job.rowHeight(r);
  let titleW = 0;
  if (titleC) for (let c = titleC[0]; c <= titleC[1]; c++) titleW += job.colWidth(c);
  // 페이지 가운데 맞춤: the printed cells sit in the middle of the body.
  const bodyH = Math.max(0, page.h - hf.topReserve - hf.bottomReserve);
  let contentH = headH + titleH;
  for (let r = ra; r <= rb; r++) contentH += job.rowHeight(r);
  const offX = setup.center_h ? Math.max(0, (page.w - width * pag.scale) / 2) : 0;
  const offY = setup.center_v ? Math.max(0, (bodyH - contentH * pag.scale) / 2) : 0;
  // Objects show the slice of the sheet this page covers, titles included.
  const x = axis(job.c0, job.colWidth);
  const y = axis(job.r0, job.rowHeight);
  // Without a print area the range reaches past every object, so its far edge may bleed.
  const open = !setup.print_area;
  const bands = (pos: typeof x, title: Span | null, a: number, b: number, head: number, size: number, last: number | null) => {
    const body = band(pos, a, b, head + size, 1, last);
    return title ? [band(pos, title[0], title[1], head, 1, null), { ...body, bleedStart: 0 }] : [body];
  };
  const rows = bands(y, titleR, ra, rb, headH, titleH, open ? job.r1 : null);
  const cols = bands(x, titleC, ca, cb, headW, titleW, open ? job.c1 : null);
  return (
    <div className="print-page" style={{ width: paper.w, height: paper.h, page: props.pageName }}>
      {header.some((x) => x) && (
        <div className="print-hf print-header" style={{ top: hf.header, left: px(m.left), right: px(m.right) }}>
          {header.map((x, i) => (
            <span key={i}>{renderHeaderFooter(x, number, props.pages ?? pag.order.length, job.file, job.title)}</span>
          ))}
        </div>
      )}
      <div
        className="print-body"
        style={{ left: px(m.left) + offX, top: px(m.top) + hf.topReserve + offY, width: page.w - offX, height: bodyH - offY }}
      >
      <div style={{ zoom: pag.scale, position: "relative", width }}>
        <table className="print-table" style={{ width }}>
          <colgroup>
            {setup.headings && <col style={{ width: headW }} />}
            {colsToDraw.map((c) => (
              <col key={c} style={{ width: job.colWidth(c) }} />
            ))}
          </colgroup>
          {setup.headings && (
            <thead>
              <tr style={{ height: headH }}>
                <th />
                {colsToDraw.map((c) => (
                  <th key={c}>{columnName(c)}</th>
                ))}
              </tr>
            </thead>
          )}
          <tbody>
            {rowsToDraw.map((r) => {
              const overflow = rowOverflow(job, r, segments);
              return (
                <tr key={r} style={{ height: job.rowHeight(r) }}>
                  {setup.headings && <th><CellText style={{ valign: "center" }}>{String(r)}</CellText></th>}
                  {colsToDraw.map((c) => {
                    if (covered.has(`${r}:${c}`)) return null;
                    const m = spans.get(`${r}:${c}`);
                    // A merge cut by the page keeps its look; its text stays where it starts.
                    const own = !m || (m.r === r && m.c === c);
                    const cell = job.cells.get(m ? `${m.r}:${m.c}` : `${r}:${c}`);
                    const st = cell?.style;
                    const w = m ? cellSpan(m.cols, colsToDraw, job.colWidth, c) : job.colWidth(c);
                    const h = m ? cellSpan(m.rows, rowsToDraw, job.rowHeight, r) : job.rowHeight(r);
                    const span = m ? undefined : centerSpan(job, r, c, colsToDraw);
                    const over = overflow.anchors.get(c);
                    // A bar or icon can stand in place of the value.
                    const spilled = overflow.sources.has(c) || hidesValue(st);
                    const shownText = cell && !m ? fittedText(job, cell, w) : (cell?.text ?? "");
                    const css = cellCss(cell?.checkbox === undefined ? cell?.style : { align: "center", ...cell.style }, !!cell?.numeric, job.font, setup.gridlines, [w, h]);
                    // Gridlines stay out of a text that runs over them, as on screen.
                    if (setup.gridlines && overflow.noLeft.has(c) && !st?.border_left) css.borderLeft = "1px solid transparent";
                    if (setup.gridlines && overflow.noRight.has(c) && !st?.border_right) css.borderRight = "1px solid transparent";
                    return (
                      <td key={c} rowSpan={m?.rows} colSpan={m?.cols} style={{ ...css, ...(over || (span && span > w) ? { overflow: "visible" } : {}) }}>
                        {own && (st?.bar || st?.icon) && <CellMarks style={st} w={w} h={h} family={job.font[0]} />}
                        {(cell?.runs || hasCellDrawing(st)) && (
                          <PrintCellDrawing style={st ?? {}} runs={cell?.runs} text={own && !spilled && cell?.checkbox === undefined ? (cell?.text ?? "") : ""} general={m ? undefined : cell?.general} numeric={cell?.numeric} error={cell?.error} merged={!!m} base={job.font} w={w} h={h} span={span} />
                        )}
                        <CellText style={st}>{!own || spilled || ((cell?.runs || needsLayout(st)) && cell?.checkbox === undefined) ? "" : cell?.checkbox === undefined ? shownText : cell.checkbox ? "☑" : "☐"}</CellText>
                        {over?.map((s) => <SpillText key={s.c} job={job} spill={s} />)}
                      </td>
                    );
                  })}
                </tr>
              );
            })}
          </tbody>
        </table>
        <PageObjects job={job} rows={rows} cols={cols} />
      </div>
      </div>
      {footer.some((x) => x) && (
        <div className="print-hf print-footer" style={{ bottom: hf.footer, left: px(m.left), right: px(m.right) }}>
          {footer.map((x, i) => (
            <span key={i}>{renderHeaderFooter(x, number, props.pages ?? pag.order.length, job.file, job.title)}</span>
          ))}
        </div>
      )}
    </div>
  );
}

/** The margin preset's name, or "" for margins of the file's own. */
export function marginPreset(setup: Pick<PageSetup, "margins">): string {
  const m = pageMargins(setup);
  const same = (a: PageMargins) => (Object.keys(a) as (keyof PageMargins)[]).every((k) => Math.abs(a[k] - m[k]) < 1e-9);
  return MARGIN_PRESETS.find((x) => same(x[1]))?.[0] ?? "";
}

/**
 * The `@page` rule: the paper (already oriented) with no margin of its own —
 * each page draws its margins, so the header and footer can print in them.
 */
export function pageCss(setup: PageSetup): string {
  const p = paperInches(setup);
  const n = (x: number) => +x.toFixed(3);
  return `@page { size: ${n(p.w)}in ${n(p.h)}in; margin: 0; }`;
}

/**
 * Page numbers run on from one sheet of a 시트 그룹 to the next, and &N counts
 * them all, unless a sheet sets its own first page number.
 */
export function numberSheets(sheets: { job: PrintJob; setup: PageSetup }[]) {
  let next = 1;
  const out = sheets.map((s) => {
    const pag = paginate(s.job, s.setup);
    const first = s.setup.first_page_number ?? next;
    next = first + pag.order.length;
    return { job: s.job, setup: { ...s.setup, first_page_number: first }, pag };
  });
  return { sheets: out, pages: out.reduce((n, s) => n + s.pag.order.length, 0) };
}

/** Every page, for the print dialog; hidden on screen. `sheets`: a 시트 그룹, each with its own paper. */
export function PrintView(props: { job: PrintJob; setup: PageSetup; sheets?: { job: PrintJob; setup: PageSetup }[] }) {
  const one = useMemo(() => paginate(props.job, props.setup), [props.job, props.setup]);
  const all = useMemo(() => (props.sheets ? numberSheets(props.sheets) : null), [props.sheets]);
  return createPortal(
    <div id="print-root">
      {all ? (
        all.sheets.map((s, n) => (
          <Fragment key={n}>
            <style>{pageCss(s.setup).replace("@page", `@page cellx-sheet-${n}`)}</style>
            {s.pag.order.map((_, i) => (
              <PageView key={i} job={s.job} setup={s.setup} pag={s.pag} index={i} pages={all.pages} pageName={`cellx-sheet-${n}`} />
            ))}
          </Fragment>
        ))
      ) : (
        <>
          <style>{pageCss(props.setup)}</style>
          {one.order.map((_, i) => (
            <PageView key={i} job={props.job} setup={props.setup} pag={one} index={i} />
          ))}
        </>
      )}
    </div>,
    document.body,
  );
}

/** 파일 → 인쇄: settings on the left, the page on the right. */
export function PrintPreviewDialog(props: {
  job: PrintJob;
  setup: PageSetup;
  hasSelection: boolean;
  selectionOnly: boolean;
  /** Sheets of the 시트 그룹 that print together (0 without one). */
  groupCount?: number;
  onScope(selection: boolean): void;
  onChange(s: PageSetup): void;
  onPrint(): void;
  onClose(): void;
}) {
  const s = props.setup;
  const pag = useMemo(() => paginate(props.job, s), [props.job, s]);
  const [index, setIndex] = useState(0);
  const i = Math.min(index, pag.order.length - 1);
  const page = paperSize(s);
  const viewScale = Math.min(0.62, 440 / page.h, 520 / page.w);
  const [titles, setTitles] = useState(formatTitleRows(s.title_rows));
  const [titleCols, setTitleCols] = useState(formatTitleCols(s.title_cols));
  const [customMargins, setCustomMargins] = useState(false);
  const custom = customMargins || marginPreset(s) === "";
  const fit = fitPages(s);
  return (
    <Modal title={tr("인쇄")} wide onClose={props.onClose}>
      <div className="modal-body print-preview">
        <div className="print-settings">
          <button className="primary big-print" onClick={props.onPrint}>
            🖨 {tr("인쇄")}
          </button>
          {!!props.groupCount && (
            <div className="hint">
              {tr("선택한 시트를 모두 인쇄합니다. 미리 보기는 활성 시트만 보여 줍니다.")} ({props.groupCount})
            </div>
          )}
          <label>
            {tr("인쇄 대상")}
            <select value={props.selectionOnly ? "s" : "a"} onChange={(e) => props.onScope(e.target.value === "s")}>
              <option value="a">{tr("활성 시트 인쇄")}</option>
              <option value="s" disabled={!props.hasSelection}>
                {tr("선택 영역 인쇄")}
              </option>
            </select>
          </label>
          <label>
            {tr("용지 방향")}
            <select value={s.landscape ? "l" : "p"} onChange={(e) => props.onChange({ ...s, landscape: e.target.value === "l" })}>
              <option value="p">{tr("세로 방향")}</option>
              <option value="l">{tr("가로 방향")}</option>
            </select>
          </label>
          <label>
            {tr("용지 크기")}
            <select value={s.paper_size ?? 9} onChange={(e) => props.onChange({ ...s, paper_size: Number(e.target.value) === 9 ? null : Number(e.target.value) })}>
              {PAPERS.map(([code, name]) => (
                <option key={code} value={code}>
                  {name}
                </option>
              ))}
              {!PAPERS.some((p) => p[0] === (s.paper_size ?? 9)) && <option value={s.paper_size ?? 9}>{tr("파일의 용지")}</option>}
            </select>
          </label>
          <label>
            {tr("여백")}
            <select
              value={custom ? "" : marginPreset(s)}
              onChange={(e) => {
                const m = MARGIN_PRESETS.find((x) => x[0] === e.target.value);
                setCustomMargins(!m);
                if (m) props.onChange({ ...s, margins: m[0] === "보통" ? null : m[1] });
              }}
            >
              {MARGIN_PRESETS.map(([name]) => (
                <option key={name} value={name}>
                  {tr(name)}
                </option>
              ))}
              <option value="">{tr("사용자 지정…")}</option>
            </select>
          </label>
          {custom && (
            <fieldset className="print-margins">
              <legend>{tr("사용자 지정 여백")} (cm)</legend>
              {MARGIN_FIELDS.map(([key, name]) => {
                const cm = +(pageMargins(s)[key] * 2.54).toFixed(2);
                return (
                  <label key={key}>
                    {tr(name)}
                    <input
                      key={cm}
                      type="number"
                      min={0}
                      step={0.1}
                      defaultValue={cm}
                      onBlur={(e) => {
                        const v = Number(e.target.value);
                        if (e.target.value !== "" && v >= 0 && v <= 50 && v !== cm) props.onChange({ ...s, margins: { ...pageMargins(s), [key]: v / 2.54 } });
                      }}
                      onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
                    />
                  </label>
                );
              })}
            </fieldset>
          )}
          <label className="check">
            <input type="checkbox" checked={!!s.center_h} onChange={(e) => props.onChange({ ...s, center_h: e.target.checked })} /> {tr("가로 가운데 맞춤")}
          </label>
          <label className="check">
            <input type="checkbox" checked={!!s.center_v} onChange={(e) => props.onChange({ ...s, center_v: e.target.checked })} /> {tr("세로 가운데 맞춤")}
          </label>
          <label>
            {tr("배율")}
            <select value={s.fit} onChange={(e) => props.onChange({ ...s, fit: e.target.value as PageSetup["fit"], fit_pages: null })}>
              <option value="None">{tr("현재 크기")}</option>
              <option value="Width">{tr("모든 열을 한 페이지에 맞추기")}</option>
              <option value="Page">{tr("한 페이지에 시트 맞추기")}</option>
            </select>
          </label>
          {fit && (
            <fieldset className="print-margins">
              <legend>{tr("자동 맞춤 쪽수 (0 = 자동)")}</legend>
              {([tr("너비"), tr("높이")] as const).map((name, k) => (
                <label key={name}>
                  {name}
                  <input
                    type="number"
                    min={0}
                    max={32767}
                    value={fit[k]}
                    onChange={(e) => {
                      const v = Number(e.target.value);
                      if (e.target.value !== "" && Number.isInteger(v) && v >= 0 && v <= 32767) props.onChange(withFitPages(s, k === 0 ? v : fit[0], k === 1 ? v : fit[1]));
                    }}
                  />
                </label>
              ))}
            </fieldset>
          )}
          {s.fit === "None" && (
            <label>
              {tr("확대/축소 (%)")}
              <input
                type="number"
                min={10}
                max={400}
                value={s.scale ?? 100}
                onChange={(e) => {
                  const v = Math.round(Number(e.target.value));
                  if (v >= 10 && v <= 400) props.onChange({ ...s, scale: v === 100 ? null : v });
                }}
              />
            </label>
          )}
          <label>
            {tr("인쇄 제목 (반복할 행)")}
            <input
              value={titles}
              placeholder={tr("예: 1:1")}
              onChange={(e) => setTitles(e.target.value)}
              onBlur={() => {
                const t = parseTitleRows(titles);
                // Text that names no rows leaves the setting as it was.
                if (!t && titles.trim()) setTitles(formatTitleRows(s.title_rows));
                else props.onChange({ ...s, title_rows: t });
              }}
            />
          </label>
          <label>
            {tr("인쇄 제목 (반복할 열)")}
            <input
              value={titleCols}
              placeholder={tr("예: A:A")}
              onChange={(e) => setTitleCols(e.target.value)}
              onBlur={() => {
                const t = parseTitleCols(titleCols);
                if (!t && titleCols.trim()) setTitleCols(formatTitleCols(s.title_cols));
                else props.onChange({ ...s, title_cols: t });
              }}
            />
          </label>
          <label>
            {tr("시작 페이지 번호")}
            <input
              type="number"
              placeholder={tr("자동")}
              value={s.first_page_number ?? ""}
              onChange={(e) => {
                const v = Number(e.target.value);
                if (e.target.value === "") props.onChange({ ...s, first_page_number: null });
                else if (Number.isInteger(v) && Math.abs(v) <= 32767) props.onChange({ ...s, first_page_number: v });
              }}
            />
          </label>
          <label>
            {tr("페이지 순서")}
            <select value={s.over_then_down ? "o" : "d"} onChange={(e) => props.onChange({ ...s, over_then_down: e.target.value === "o" })}>
              <option value="d">{tr("위에서 아래로, 그다음 오른쪽")}</option>
              <option value="o">{tr("왼쪽에서 오른쪽으로, 그다음 아래")}</option>
            </select>
          </label>
          <label className="check">
            <input type="checkbox" checked={s.gridlines} onChange={(e) => props.onChange({ ...s, gridlines: e.target.checked })} /> {tr("눈금선 인쇄")}
          </label>
          <label className="check">
            <input type="checkbox" checked={s.headings} onChange={(e) => props.onChange({ ...s, headings: e.target.checked })} /> {tr("행/열 머리글 인쇄")}
          </label>
          <label className="check">
            <input type="checkbox" checked={s.page_numbers} onChange={(e) => props.onChange({ ...s, page_numbers: e.target.checked })} /> {tr("바닥글에 페이지 번호")}
          </label>
          <div className="muted">{tr("PDF는 인쇄 창에서 「PDF로 저장」(Windows: Microsoft Print to PDF)을 고르세요.")}</div>
        </div>
        <div className="print-stage">
          <div className="print-sheet" style={{ width: page.w * viewScale + 2, height: page.h * viewScale + 2 }}>
            <div style={{ transform: `scale(${viewScale})`, transformOrigin: "0 0" }}>
              <PageView job={props.job} setup={s} pag={pag} index={i} />
            </div>
          </div>
          <div className="cf-row print-nav">
            <button disabled={i === 0} onClick={() => setIndex(i - 1)}>
              ◀
            </button>
            <span>
              {i + 1} / {pag.order.length} {tr("페이지")}
            </span>
            <button disabled={i >= pag.order.length - 1} onClick={() => setIndex(i + 1)}>
              ▶
            </button>
          </div>
        </div>
      </div>
    </Modal>
  );
}
