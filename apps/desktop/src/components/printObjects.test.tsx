import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import type { ChartAnchor, PageSetup } from "../api";
import { type PrintJob, PageView, paginate } from "./Print";
import { axis, band, drawings, extendToObjects, inBand } from "./printObjects";
import { stillOffset } from "./Timeline";

const anchor = (row: number, col: number, width: number, height: number, extra: Partial<ChartAnchor> = {}): ChartAnchor => ({ row, col, dx: 0, dy: 0, width, height, ...extra });

const setup = { landscape: false, fit: "None", gridlines: false, headings: false, page_numbers: false, title_rows: null, print_area: null, row_breaks: [11], col_breaks: [3] } as unknown as PageSetup;

const picture = (a: ChartAnchor) => ({ picture: { id: 1, sheet: 0, name: "그림", mime: "image/png", anchor: a, ratio: 1 }, url: "data:image/png;base64,AA" });

const job = (extra: Partial<PrintJob>): PrintJob => ({ title: "S", file: "f", r0: 1, c0: 1, r1: 20, c1: 4, colWidth: () => 80, rowHeight: () => 20, cells: new Map(), merges: [], font: ["Arial", 11], charts: [], pictures: [], ...extra });

/** Each page's picture windows as [window left, top, width, height, picture left, top]. */
function windows(j: PrintJob, s: PageSetup = setup): number[][][] {
  const pag = paginate(j, s);
  return pag.order.map((_, i) => {
    const html = renderToStaticMarkup(<PageView job={j} setup={s} pag={pag} index={i} />);
    const found = html.matchAll(
      /class="print-objects" style="left:(-?\d+)(?:px)?;top:(-?\d+)(?:px)?;width:(\d+)px;height:(\d+)px"><div style="[^"]*"><div class="print-picture" style="position:absolute;left:(-?\d+)(?:px)?;top:(-?\d+)/g,
    );
    return [...found].map((m) => m.slice(1).map(Number));
  });
}

describe("objects across page breaks", () => {
  it("widens the range to the last cell an object covers", () => {
    const range = { r0: 1, c0: 1, r1: 2, c1: 2 };
    const size = [() => 80, () => 20] as const;
    expect(extendToObjects(range, [anchor(2, 2, 200, 50, { dx: 10, dy: 5 })], ...size)).toEqual({ r0: 1, c0: 1, r1: 4, c1: 4 });
    // Ending on a boundary (or a rounding error past it) takes no further cell.
    expect(extendToObjects(range, [anchor(1, 1, 240.2, 60)], ...size)).toEqual({ r0: 1, c0: 1, r1: 3, c1: 3 });
    expect(extendToObjects(range, [anchor(50, 50, 100, 100, { no_print: true })], ...size)).toEqual(range);
    // A hidden column takes no width.
    expect(extendToObjects(range, [anchor(1, 1, 100, 10)], (c) => (c === 2 ? 0 : 80), size[1]).c1).toBe(3);
  });

  it("measures from the first printed row or column, both ways", () => {
    const at = axis(3, (i) => i * 10);
    expect([1, 2, 3, 4, 5].map(at)).toEqual([-30, -20, 0, 30, 70]);
  });

  it("bleeds only at the sheet's edges and skips objects that only touch a band", () => {
    const x = axis(1, () => 80);
    const b = band(x, 3, 4, 40, 1, 4);
    expect(b).toEqual({ from: 160, to: 320, at: 40, bleedStart: 0, bleedEnd: 8 });
    expect(inBand(b, 0, 160)).toBe(false);
    expect(inBand(b, 0, 161)).toBe(true);
    expect(inBand(b, 320, 10)).toBe(false);
    // A horizontal line has no height.
    expect(inBand(b, 200, 0)).toBe(true);
  });

  it("continues on the pages below and to the right, offset by the pages before", () => {
    // From column B, row 9 (x 80, y 160), 160 × 100: over both breaks.
    const [a, b, c, d] = windows(job({ pictures: [picture(anchor(9, 2, 160, 100))] }));
    expect(a).toEqual([[-8, -8, 168, 208, 80, 160]]);
    expect(b).toEqual([[-8, 0, 168, 208, 80, -40]]);
    expect(c).toEqual([[0, -8, 168, 208, -80, 160]]);
    expect(d).toEqual([[0, 0, 168, 208, -80, -40]]);
  });

  it("follows headings, over-then-down order and repeated title rows", () => {
    const j = job({ pictures: [picture(anchor(1, 1, 200, 300))] });
    const s = { ...setup, headings: true, over_then_down: true, title_rows: [1, 2] as [number, number] };
    const [first, right, below] = windows(j, s);
    expect(first).toEqual([[32, 12, 168, 208, 0, 0]]);
    expect(right).toEqual([[40, 12, 168, 208, -160, 0]]);
    // Page below: the title rows' slice again, then rows 11 on under it.
    expect(below).toEqual([
      [32, 12, 168, 48, 0, 0],
      [32, 60, 168, 208, 0, -200],
    ]);
  });

  it("clips to the print area without bleeding past its far edge", () => {
    const s = { ...setup, print_area: { r0: 3, c0: 2, r1: 8, c1: 2 }, row_breaks: [], col_breaks: [] };
    const [page] = windows(job({ r0: 3, c0: 2, r1: 8, c1: 2, pictures: [picture(anchor(1, 1, 400, 400))] }), s);
    expect(page).toEqual([[0, 0, 80, 120, -80, -40]]);
  });

  it("draws each object once however many pages show it, and not when 개체 인쇄 is off", () => {
    const j = job({ pictures: [picture(anchor(1, 1, 300, 380))] });
    expect(drawings(j)).toBe(drawings(j));
    expect(drawings(job({ pictures: [picture(anchor(1, 1, 300, 380, { no_print: true }))] }))).toEqual([]);
  });

  it("starts a printed timeline where it was scrolled to", () => {
    expect(stillOffset(2.5, 0, 24, 40, 254)).toBe(100);
    expect(stillOffset(100, 0, 24, 40, 254)).toBe(720);
    expect(stillOffset(undefined, 80, 24, 40, 254)).toBe(0);
    expect(stillOffset(undefined, 400, 24, 40, 254)).toBe(400);
    expect(stillOffset(3, 0, 2, 40, 254)).toBe(0);
  });
});
