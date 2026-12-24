import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import type { CellView, ChartAnchor, PageSetup } from "../api";
import { type PrintJob, PageView, paginate } from "./Print";
import { formatTitleCols, parseTitleCols, parseTitleRows, printRange, repeating, titleStrips } from "./printTitles";

const setup = { landscape: false, fit: "None", gridlines: false, headings: false, page_numbers: false, title_rows: null, title_cols: null, print_area: null, row_breaks: [], col_breaks: [] } as unknown as PageSetup;

const job = (extra: Partial<PrintJob> = {}): PrintJob => ({ title: "S", file: "f", r0: 1, c0: 1, r1: 100, c1: 12, colWidth: () => 100, rowHeight: () => 20, cells: new Map(), merges: [], font: ["Arial", 11], charts: [], pictures: [], ...extra });

const cells = (j: PrintJob) => {
  const out = new Map<string, CellView>();
  for (let r = 1; r <= j.r1; r++) for (let c = 1; c <= j.c1; c++) out.set(`${r}:${c}`, { row: r, col: c, text: `[${r},${c}]` } as CellView);
  return out;
};

const html = (j: PrintJob, s: PageSetup, i: number) => renderToStaticMarkup(<PageView job={j} setup={s} pag={paginate(j, s)} index={i} />);
/** The cell texts of each table row of a page. */
const table = (j: PrintJob, s: PageSetup, i: number) =>
  [...html(j, s, i).matchAll(/<tr[^>]*>(.*?)<\/tr>/g)].map((tr) => [...tr[1].matchAll(/<td([^>]*)>(.*?)<\/td>/g)].map((td) => td[2].replace(/<[^>]+>/g, "")));

describe("print title text", () => {
  it("reads rows and columns, with or without $", () => {
    expect(parseTitleRows("$2:$1")).toEqual([1, 2]);
    expect(parseTitleRows("3")).toEqual([3, 3]);
    expect(parseTitleRows("A:B")).toBeNull();
    expect(parseTitleCols("$a:$AB")).toEqual([1, 28]);
    expect(parseTitleCols("XFE")).toBeNull();
    expect(parseTitleCols("1:2")).toBeNull();
    expect(formatTitleCols([1, 28])).toBe("A:AB");
  });

  it("repeats only the titles before a page, and none that would fill it", () => {
    const at = repeating([2, 3], () => 20);
    expect(at(1, 500)).toEqual({ lines: null, length: 0 });
    expect(at(3, 500)).toEqual({ lines: [2, 2], length: 20 });
    expect(at(9, 500)).toEqual({ lines: [2, 3], length: 40 });
    expect(at(9, 40)).toEqual({ lines: null, length: 0 });
  });
});

describe("columns repeated at the left", () => {
  // A4 at normal margins: 659 × 979 pixels.
  const s: PageSetup = { ...setup, title_rows: [1, 1], title_cols: [1, 2] };

  it("takes page width and height from every later page", () => {
    expect(paginate(job(), setup).colPages).toEqual([[1, 6], [7, 12]]);
    const pag = paginate(job(), s);
    expect(pag.colPages).toEqual([[1, 6], [7, 10], [11, 12]]);
    expect(pag.titleCols).toEqual([null, [1, 2], [1, 2]]);
    expect(pag.rowPages).toEqual([[1, 48], [49, 95], [96, 100]]);
  });

  it("draws the corner, the title rows and the title columns around each page", () => {
    const j = job();
    j.cells = cells(j);
    const pag = paginate(j, s);
    const last = pag.order.findIndex(([r, c]) => r === 1 && c === 1);
    const rows = table(j, s, last);
    expect(rows[0]).toEqual(["[1,1]", "[1,2]", "[1,7]", "[1,8]", "[1,9]", "[1,10]"]);
    expect(rows[1].slice(0, 3)).toEqual(["[49,1]", "[49,2]", "[49,7]"]);
    expect(rows).toHaveLength(48);
  });

  it("puts headings on the title columns too", () => {
    const page = html(job(), { ...s, headings: true, over_then_down: true }, 1);
    expect([...page.matchAll(/<th>([A-Z]+)<\/th>/g)].map((m) => m[1]).slice(0, 4)).toEqual(["A", "B", "G", "H"]);
  });

  it("keeps both page orders", () => {
    expect(paginate(job(), s).order.slice(0, 4)).toEqual([[0, 0], [1, 0], [2, 0], [0, 1]]);
    expect(paginate(job(), { ...s, over_then_down: true }).order.slice(0, 4)).toEqual([[0, 0], [0, 1], [0, 2], [1, 0]]);
  });

  it("repeats titles lying outside the print area and fits them in", () => {
    const area = job({ r0: 10, c0: 5, r1: 30, c1: 8 });
    const whole = paginate(area, { ...s, fit: "Page" });
    expect([whole.rowPages.length, whole.colPages.length]).toEqual([1, 1]);
    expect([whole.titleRows[0], whole.titleCols[0]]).toEqual([[1, 1], [1, 2]]);
    const tight = paginate({ ...area, c1: 20 }, { ...s, fit: "Page", fit_pages: [1, 1] });
    expect(tight.colPages).toHaveLength(1);
    expect(tight.scale).toBeCloseTo(659 / 1800);
  });

  it("shrinks to several pages wide with the titles counted", () => {
    const pag = paginate(job({ c1: 30 }), { ...s, fit: "Page", fit_pages: [2, 0] });
    expect(pag.colPages).toHaveLength(2);
    expect(pag.titleCols[1]).toEqual([1, 2]);
  });

  it("reads the title cells outside the range", () => {
    expect(titleStrips({ r0: 10, c0: 5, r1: 30, c1: 8 }, [1, 2], [2, 9])).toEqual([
      { r0: 1, c0: 5, r1: 2, c1: 8 },
      { r0: 10, c0: 2, r1: 30, c1: 4 },
      { r0: 1, c0: 2, r1: 2, c1: 4 },
    ]);
    expect(titleStrips({ r0: 1, c0: 1, r1: 30, c1: 8 }, [1, 2], null)).toEqual([]);
  });

  it("clips a merged cell to what the page shows", () => {
    const j = job({ merges: [{ r: 1, c: 1, h: 1, w: 12 }] });
    j.cells = cells(j);
    const spans = (i: number) => [...html(j, s, i).split("</tr>")[0].matchAll(/<td(?: colSpan| colspan)?[^>]*?col[sS]pan="(\d+)"[^>]*>(.*?)<\/td>/g)].map((m) => [Number(m[1]), m[2].replace(/<[^>]+>/g, "")]);
    const pag = paginate(j, s);
    expect(spans(0)).toEqual([[6, "[1,1]"]]);
    // The second column page: A, B and G to J, one piece, its text on the first page.
    expect(spans(pag.order.findIndex(([r, c]) => r === 0 && c === 1))).toEqual([[6, "[1,1]"]]);
  });

  it("continues an object past the title columns", () => {
    const anchor: ChartAnchor = { row: 2, col: 1, dx: 0, dy: 0, width: 800, height: 40 };
    const j = job({ r1: 10, pictures: [{ picture: { id: 1, sheet: 0, name: "그림", mime: "image/png", anchor, ratio: 1 }, url: "data:image/png;base64,AA" }] });
    const windows = (i: number) =>
      [...html(j, s, i).matchAll(/class="print-objects" style="left:(-?\d+)(?:px)?;top:(-?\d+)(?:px)?;width:(\d+)px/g)].map((m) => m.slice(1).map(Number));
    // Page 2: columns A:B again (the object's first 200px), then G onward from x 600.
    expect(windows(1)).toEqual([[-8, -8, 208], [200, -8, 400]]);
  });
});

describe("the printed range", () => {
  const anchor: ChartAnchor = { row: 1, col: 1, dx: 0, dy: 0, width: 1000, height: 40 };
  const size = [() => 100, () => 20] as const;

  it("is the print area, or the used cells widened to the objects", () => {
    expect(printRange(null, 5, 3, [anchor], ...size)).toEqual({ r0: 1, c0: 1, r1: 5, c1: 10 });
    expect(printRange({ r0: 2, c0: 2, r1: 4, c1: 4 }, 5, 3, [anchor], ...size)).toEqual({ r0: 2, c0: 2, r1: 4, c1: 4 });
    expect(printRange(null, 1_000_000, 1, [], ...size).r1).toBe(20001);
  });
});
