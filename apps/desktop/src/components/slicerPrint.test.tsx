import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import type { PageSetup, SlicerView } from "../api";
import { type PrintJob, PageView, paginate, togglePrint } from "./Print";
import { firstShownRow } from "./Slicer";

const slicer = (id: number, row: number, extra: Partial<SlicerView> = {}): SlicerView => ({
  slicer: { id, sheet: 0, name: `s${id}`, caption: `지역${id}`, table: "표1", column: "지역", columns: 1, anchor: { row, col: 1, dx: 0, dy: 0, width: 190, height: 250 } },
  items: [
    { text: "대구", selected: true, available: true },
    { text: "부산", selected: false, available: true },
    { text: "서울", selected: false, available: false },
  ],
  filtered: true,
  ...extra,
});

const setup = { landscape: false, fit: "None", gridlines: false, headings: false, page_numbers: false, row_breaks: [11], col_breaks: [] } as unknown as PageSetup;

function job(slicers: (SlicerView & { firstRow?: number })[]): PrintJob {
  return { title: "Sheet1", file: "a", r0: 1, c0: 1, r1: 20, c1: 4, colWidth: () => 80, rowHeight: () => 20, cells: new Map(), merges: [], font: ["Arial", 11], charts: [], pictures: [], slicers };
}

function pages(j: PrintJob): string[] {
  const pag = paginate(j, setup);
  return pag.order.map((_, i) => renderToStaticMarkup(<PageView job={j} setup={setup} pag={pag} index={i} />));
}

describe("printed slicers", () => {
  it("draw on the page of their top-left cell with their title and item states", () => {
    const [first, second] = pages(job([slicer(1, 2), slicer(2, 12)]));
    expect(first).toContain("지역1");
    expect(first).not.toContain("지역2");
    expect(second).toContain("지역2");
    expect(first).toContain("left:0;top:20px;width:190px;height:250px");
    expect(first).toMatch(/slicer-item on "[^>]*>대구/);
    expect(first).toMatch(/slicer-item  "[^>]*>부산/);
    expect(first).toMatch(/slicer-item  empty"[^>]*>서울/);
  });

  it("start at the button row the slicer is scrolled to", () => {
    const [page] = pages(job([{ ...slicer(1, 2), firstRow: 1 }]));
    expect(page).not.toContain("대구");
    expect(page).toContain("부산");
    expect([0, 0.05, 0.5, 1, 1.9].map(firstShownRow)).toEqual([0, 0, 1, 1, 2]);
  });

  it("are left out when 개체 인쇄 is off", () => {
    const off = { ...slicer(1, 2), slicer: togglePrint(slicer(1, 2).slicer) };
    expect(pages(job([off]))[0]).not.toContain("지역1");
    expect(togglePrint(off.slicer).anchor.no_print).toBe(false);
  });
});
