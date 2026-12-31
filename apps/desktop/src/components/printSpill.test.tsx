import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import type { CellView, PageSetup } from "../api";
import { PageView, paginate, type PrintJob } from "./Print";
import { extendToText, fittedText, rowOverflow } from "./printSpill";

const long = "a text much wider than one column of the sheet";
const cell = (col: number, text: string, more: Partial<CellView> = {}): [string, CellView] => [`1:${col}`, { row: 1, col, text, numeric: false, error: false, bridge: false, ...more }];
const job = (cells: [string, CellView][], c1 = 8, merges: PrintJob["merges"] = []) =>
  ({ title: "s", file: "f", r0: 1, c0: 1, r1: 1, c1, colWidth: () => 60, rowHeight: () => 20, cells: new Map(cells), merges, font: ["맑은 고딕", 11], charts: [], pictures: [] }) as unknown as PrintJob;
const seg = (a: number, b: number) => [{ a, b, cols: Array.from({ length: b - a + 1 }, (_, i) => a + i) }];
const over = (j: PrintJob, a = 1, b = 8) => [...rowOverflow(j, 1, seg(a, b)).anchors.values()].flat().map((s) => s.cols);

describe("text past its cell in print", () => {
  it("stops before a cell with a value and stays out of wrapped, merged and numeric cells", () => {
    expect(over(job([cell(1, long), cell(3, "x")]))).toEqual([[1, 2]]);
    expect(over(job([cell(1, long, { style: { wrap: true } })]))).toEqual([]);
    expect(over(job([cell(1, long)], 8, [{ r: 1, c: 1, h: 1, w: 2 }]))).toEqual([]);
    expect(over(job([cell(1, "123456789012345", { numeric: true })]))).toEqual([]);
    expect(fittedText(job([]), cell(1, "123456789012345", { numeric: true })[1], 60)).toMatch(/^#+$/);
    expect(fittedText(job([]), cell(1, "12", { numeric: true })[1], 60)).toBe("12");
  });

  it("goes left for right-aligned text and on into the next page", () => {
    expect(over(job([cell(8, long, { style: { align: "right" } })]))[0].at(0)).toBeLessThan(5);
    const j = job([cell(2, long)]);
    expect(over(j, 1, 3)).toEqual([[2, 3]]);
    expect(over(j, 4, 8)[0][0]).toBe(4);
  });

  it("takes the columns the text reaches into a range without a print area", () => {
    const j = job([cell(1, long)], 1);
    expect(extendToText(j, j).c1).toBeGreaterThan(4);
    const short = job([cell(1, "a")], 1);
    expect(extendToText(short, short).c1).toBe(1);
  });

  it("draws the text once, over the gridlines and without changing the row", () => {
    const j = job([cell(1, long)]);
    const setup = { sheet: 0, landscape: false, fit: "None", gridlines: true, headings: false, title_rows: null, row_breaks: [], col_breaks: [], page_numbers: false, print_area: null, header: ["", "", ""], footer: ["", "", ""] } as PageSetup;
    const html = renderToStaticMarkup(<PageView job={j} setup={setup} pag={paginate(j, setup)} index={0} />);
    expect(html.split(long)).toHaveLength(2);
    expect(html).toContain('class="print-spill"');
    expect(html).toContain("border-right:1px solid transparent");
    expect(html).toContain('<tr style="height:20px">');
  });
});
