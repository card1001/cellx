// Text that runs past its cell on paper: over empty neighbours as the grid draws
// it (`grid/spill.ts`), and on into the next page as Excel prints it.
import type { CellView } from "../api";
import { fontCss } from "../grid/Grid";
import { needsLayout } from "../grid/cellText";
import { fitGeneral } from "../grid/general";
import { layoutOverflow, SPILL_LIMIT, spillColumns, type Side } from "../grid/spill";
import type { Merge } from "../grid/sources";
import type { PrintJob } from "./Print";
import { measureIn, PrintCellDrawing, printLayout } from "./PrintCell";

const PAD = 3;

function measureCell(job: PrintJob, cell: CellView): (t: string) => number {
  return measureIn(fontCss(cell.style, job.font, 1), ((cell.style?.size ?? job.font[1]) * 4) / 3);
}

/** A number as a column `w` wide shows it: General takes the digits it has room for, else ###. */
export function fittedText(job: PrintJob, cell: CellView, w: number): string {
  const st = cell.style;
  if (!cell.numeric || st?.wrap || cell.runs || needsLayout(st) || !cell.text) return cell.text;
  const measure = measureCell(job, cell);
  const room = w - 2 * PAD;
  const text = (cell.general !== undefined ? fitGeneral(cell.general, (t) => measure(t) <= room) : null) ?? cell.text;
  return measure(text) > room ? "#".repeat(Math.max(1, Math.floor(room / (measure("#") || 1)))) : text;
}

/** The side and width a cell's text asks for past its own column; null when it stays. */
function overflowOf(job: PrintJob, r: number, c: number, cell: CellView): { side: Side; needed: number } | null {
  const st = cell.style;
  if (!cell.text || cell.checkbox !== undefined || st?.wrap || st?.align === "centerContinuous") return null;
  if ((st?.bar && !st.bar.show_value) || (st?.icon && !st.icon.show_value)) return null;
  const w = job.colWidth(c);
  if (w <= 0 || inMerge(job, r, c)) return null;
  if (cell.runs || (st && needsLayout(st))) {
    const { rich, l } = printLayout({ ...cell, style: st ?? {}, base: job.font, w, h: job.rowHeight(r) });
    const laid = rich ?? l;
    return laid && layoutOverflow(laid, st ?? {}, w, PAD);
  }
  if (cell.numeric) return null;
  const needed = measureCell(job, cell)(cell.text) + 2 * PAD;
  if (needed <= w) return null;
  return { side: st?.align === "right" ? "right" : st?.align === "center" || (!st?.align && cell.error) ? "center" : "left", needed };
}

const mergeRows = new WeakMap<Merge[], Map<number, Merge[]>>();
function inMerge(job: PrintJob, r: number, c: number): boolean {
  let rows = mergeRows.get(job.merges);
  if (!rows) mergeRows.set(job.merges, (rows = new Map()));
  let list = rows.get(r);
  if (!list) rows.set(r, (list = job.merges.filter((m) => r >= m.r && r < m.r + m.h)));
  return list.some((m) => c >= m.c && c < m.c + m.w);
}

function columnsOf(job: PrintJob, r: number, c: number, o: { side: Side; needed: number }) {
  return spillColumns({
    c,
    align: o.side,
    needed: o.needed,
    width: job.colWidth,
    isEmpty: (x) => !job.cells.get(`${r}:${x}`)?.text && !inMerge(job, r, x),
    count: 16384,
  });
}

export interface Spill {
  r: number;
  c: number;
  cell: CellView;
  /** The columns of one page segment the text shows on. */
  cols: number[];
}

/**
 * The texts of row `r` that run over cells, for each stretch of columns a page
 * draws (title columns and its own). A text may start on another page.
 */
export function rowOverflow(job: PrintJob, r: number, segments: { a: number; b: number; cols: number[] }[]) {
  const anchors = new Map<number, Spill[]>();
  const sources = new Set<number>();
  const noLeft = new Set<number>();
  const noRight = new Set<number>();
  for (const seg of segments) {
    for (let c = Math.max(1, seg.a - SPILL_LIMIT); c <= seg.b + SPILL_LIMIT; c++) {
      const cell = job.cells.get(`${r}:${c}`);
      if (!cell) continue;
      const o = overflowOf(job, r, c, cell);
      if (!o) continue;
      const { from, to } = columnsOf(job, r, c, o);
      const cols = seg.cols.filter((x) => x >= from && x <= to);
      if (!cols.length) continue;
      anchors.set(cols[0], [...(anchors.get(cols[0]) ?? []), { r, c, cell, cols }]);
      if (cols.includes(c)) sources.add(c);
      for (let i = 1; i < cols.length; i++) {
        noRight.add(cols[i - 1]);
        noLeft.add(cols[i]);
      }
    }
  }
  return { anchors, sources, noLeft, noRight };
}

/** A print range without a print area also takes in the columns text runs on to. */
export function extendToText<T extends { c0: number; c1: number; r0: number; r1: number }>(range: T, job: Omit<PrintJob, "r0" | "r1" | "c0" | "c1">): T {
  const last = new Map<number, number>();
  for (const cell of job.cells.values()) {
    if (cell.text && cell.row >= range.r0 && cell.row <= range.r1 && cell.col > (last.get(cell.row) ?? 0)) last.set(cell.row, cell.col);
  }
  const whole = { ...job, ...range } as PrintJob;
  let c1 = range.c1;
  for (const [r, c] of last) {
    if (c < range.c0 || c > range.c1 || c + SPILL_LIMIT <= range.c1) continue;
    const cell = job.cells.get(`${r}:${c}`)!;
    const o = overflowOf(whole, r, c, cell);
    if (o) c1 = Math.max(c1, columnsOf(whole, r, c, o).to);
  }
  return { ...range, c1 };
}

/** One overflowing text, placed in the first column it shows on. */
export function SpillText({ job, spill }: { job: PrintJob; spill: Spill }) {
  const { r, c, cell, cols } = spill;
  const st = cell.style;
  const width = cols.reduce((n, x) => n + job.colWidth(x), 0);
  let offset = 0;
  for (let x = cols[0]; x < c; x++) offset += job.colWidth(x);
  for (let x = c; x < cols[0]; x++) offset -= job.colWidth(x);
  const w = job.colWidth(c);
  const h = job.rowHeight(r);
  if (cell.runs || (st && needsLayout(st))) {
    return (
      <div className="print-spill" style={{ width }}>
        <PrintCellDrawing style={{ ...st, diagonal: undefined }} text={cell.text} runs={cell.runs} numeric={cell.numeric} error={cell.error} general={cell.general} base={job.font} w={w} h={h} over={{ offset, width }} />
      </div>
    );
  }
  const align = st?.align ?? (cell.error ? "center" : "left");
  return (
    <div className="print-spill" style={{ width, font: fontCss(st, job.font, 1), color: st?.color }}>
      <div
        className="print-cell"
        style={{
          left: offset,
          width: w,
          right: "auto",
          boxSizing: "border-box",
          overflow: "visible",
          alignItems: st?.valign === "top" ? "flex-start" : st?.valign === "center" ? "center" : "flex-end",
          justifyContent: align === "right" ? "flex-end" : align === "center" ? "center" : "flex-start",
        }}
      >
        <span style={{ flex: "none", whiteSpace: "pre", textDecoration: [st?.underline ? "underline" : "", st?.strike ? "line-through" : ""].join(" ").trim() || undefined }}>{cell.text}</span>
      </div>
    </div>
  );
}
