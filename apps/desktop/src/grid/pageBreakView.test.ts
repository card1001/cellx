import { describe, expect, it } from "vitest";
import type { PageSetup } from "../api";
import { paginate, type PrintJob } from "../components/Print";
import { dragPageLine, pageIndex, pageLineAt, type PagePreview, type ScreenAxis } from "./pageBreakView";

const base: PageSetup = { sheet: 0, landscape: false, fit: "None", gridlines: false, headings: false, title_rows: null, row_breaks: [], col_breaks: [], page_numbers: false, print_area: null, header: ["", "", ""], footer: ["", "", ""] };
const job = { r0: 1, r1: 120, c0: 1, c1: 4, colWidth: () => 100, rowHeight: () => 20 } as unknown as PrintJob;
const pages = (s: PageSetup) => paginate({ ...job, ...(s.print_area ?? {}) }, s);
const preview = (s: PageSetup): PagePreview => {
  const p = pages(s);
  return { area: s.print_area ?? { r0: 1, c0: 1, r1: 120, c1: 4 }, rowPages: p.rowPages, colPages: p.colPages, overThenDown: false, manualRows: s.row_breaks, manualCols: s.col_breaks };
};
const drag = (s: PageSetup, line: Parameters<typeof dragPageLine>[2]["line"], to: number) => dragPageLine(s, preview(s), { line, to }, pages);
const br = (at: number) => ({ axis: "row", kind: "break", at }) as const;

describe("dragging page breaks", () => {
  const second = preview(base).rowPages[1][0];
  const third = preview(base).rowPages[2][0];

  it("makes a moved automatic break manual", () => {
    expect(second).toBe(49);
    expect(drag(base, br(second), 30)).toEqual({ ...base, row_breaks: [30] });
    expect(drag(base, br(second), second)).toBeNull();
  });

  it("removes a manual break dragged out of the range", () => {
    const s = { ...base, row_breaks: [30] };
    expect(drag(s, br(30), 500)!.row_breaks).toEqual([]);
    expect(drag(s, br(30), 1)!.row_breaks).toEqual([]);
    expect(drag(base, br(second), 500)).toBeNull();
  });

  it("shrinks the scale for a page longer than the paper, keeping earlier pages", () => {
    const next = drag(base, br(third), third + 10)!;
    expect(next.scale).toBeLessThan(100);
    expect(next.row_breaks).toEqual([second, third + 10]);
    expect(pages(next).rowPages.slice(0, 2)).toEqual([[1, second - 1], [second, third + 9]]);
  });

  it("moves the print area by its border", () => {
    expect(drag(base, { axis: "row", kind: "edge", side: "end" }, 51)!.print_area).toEqual({ r0: 1, c0: 1, r1: 50, c1: 4 });
    expect(drag(base, { axis: "col", kind: "edge", side: "start" }, 3)!.print_area).toEqual({ r0: 1, c0: 3, r1: 120, c1: 4 });
    // It keeps at least one row.
    expect(drag(base, { axis: "row", kind: "edge", side: "end" }, 1)!.print_area!.r1).toBe(1);
  });

  it("numbers pages down then over, and finds the line under the pointer", () => {
    const p = preview({ ...base, col_breaks: [3] });
    expect(pageIndex(p, 1, 0)).toBe(1);
    expect(pageIndex({ ...p, overThenDown: true }, 1, 0)).toBe(2);
    const rows: ScreenAxis = { pos: (i) => (i - 1) * 20, size: () => 20, zoom: 1 };
    const cols: ScreenAxis = { pos: (i) => (i - 1) * 100, size: () => 100, zoom: 1 };
    const at = (x: number, y: number) => pageLineAt(p, x, y, rows, cols, () => true, () => true);
    expect(at(50, 961)).toEqual(br(49));
    expect(at(201, 50)).toEqual({ axis: "col", kind: "break", at: 3 });
    expect(at(399, 50)).toEqual({ axis: "col", kind: "edge", side: "end" });
    expect(at(50, 50)).toBeNull();
  });
});
