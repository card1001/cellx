import { describe, expect, it } from "vitest";
import type { PageSetup } from "../api";
import { headerFooterLayout, marginPreset, pageCss, pageSize, paginate, paperSize, type PrintJob, fitPages, pageNumber, pageTexts, withFitPages } from "./Print";

const base: PageSetup = {
  sheet: 0,
  landscape: false,
  fit: "None",
  gridlines: false,
  headings: false,
  title_rows: null,
  row_breaks: [],
  col_breaks: [],
  page_numbers: false,
  print_area: null,
  header: ["", "", ""],
  footer: ["", "", ""],
};

describe("paper, margins and scale", () => {
  it("prints A4 at normal margins by default", () => {
    expect(pageSize(base)).toEqual({ w: 659, h: 979 });
    expect(pageSize({ ...base, landscape: true })).toEqual({ w: 988, h: 650 });
    expect(pageCss(base)).toBe("@page { size: 8.268in 11.693in; margin: 0; }");
  });

  it("uses the file's paper and margins", () => {
    const s: PageSetup = { ...base, paper_size: 1, margins: { left: 0.25, right: 0.25, top: 0.75, bottom: 0.75, header: 0.3, footer: 0.3 } };
    expect(pageSize(s)).toEqual({ w: 768, h: 912 });
    expect(marginPreset(s)).toBe("좁게");
    expect(marginPreset({ margins: { left: 0.3, right: 0.3, top: 0.5, bottom: 0.5, header: 0.2, footer: 0.2 } })).toBe("");
    expect(pageCss({ ...s, landscape: true })).toBe("@page { size: 11in 8.5in; margin: 0; }");
  });

  it("scales the pages when not fitting", () => {
    const job = { r0: 1, r1: 200, c0: 1, c1: 3, colWidth: () => 100, rowHeight: () => 20 } as unknown as PrintJob;
    const full = paginate(job, base);
    const half = paginate(job, { ...base, scale: 50 });
    expect(half.scale).toBe(0.5);
    expect(half.rowPages.length).toBeLessThan(full.rowPages.length);
  });
});

describe("header and footer margins", () => {
  const job = { r0: 1, r1: 400, c0: 1, c1: 3, colWidth: () => 100, rowHeight: () => 20 } as unknown as PrintJob;
  const withText: PageSetup = { ...base, header: ["", "&A", ""], footer: ["", "&P", ""] };

  it("prints the header and footer inside the margins", () => {
    expect(paperSize(base)).toEqual({ w: 794, h: 1123 });
    // Normal margins: header 0.3in from the top edge, the body 0.75in.
    expect(headerFooterLayout(withText)).toEqual({ header: 29, footer: 29, topReserve: 0, bottomReserve: 0 });
    // So they take no rows from the page, as in Excel.
    expect(paginate(job, withText).rowPages).toEqual(paginate(job, base).rowPages);
  });

  it("moves the body only when a margin cannot hold the line", () => {
    const tight: PageSetup = { ...withText, margins: { left: 0.5, right: 0.5, top: 0.3, bottom: 0.3, header: 0.2, footer: 0.2 } };
    // 0.2in + one 16px line reaches 35px, past the 0.3in (29px) top margin.
    expect(headerFooterLayout(tight)).toEqual({ header: 19, footer: 19, topReserve: 6, bottomReserve: 6 });
    expect(headerFooterLayout({ ...tight, header: ["", "", ""], footer: ["", "", ""] }).topReserve).toBe(0);
    const rows = (s: PageSetup) => paginate(job, s).rowPages[0][1] - paginate(job, s).rowPages[0][0] + 1;
    expect(rows(tight)).toBeLessThan(rows({ ...tight, header: ["", "", ""], footer: ["", "", ""] }));
  });
});

describe("page setup of xlsx files", () => {
  const job: PrintJob = { title: "S", file: "f.xlsx", r0: 1, c0: 1, r1: 200, c1: 20, cells: new Map(), rowHeight: () => 20, colWidth: () => 100, merges: [], charts: [], pictures: [], font: ["Arial", 11] };

  it("shrinks to the pages wide and tall", () => {
    const pag = paginate(job, { ...base, fit: "Page", fit_pages: [2, 3] });
    expect(pag.colPages.length).toBeLessThanOrEqual(2);
    expect(pag.rowPages.length).toBeLessThanOrEqual(3);
    expect(pag.scale).toBeGreaterThan(paginate(job, { ...base, fit: "Page" }).scale);
    const wide = paginate({ ...job, c1: 100 }, { ...base, fit: "Page", fit_pages: [0, 1] });
    expect(wide.rowPages.length).toBe(1);
    expect(wide.colPages.length).toBeGreaterThan(1);
  });

  it("keeps the plain fits as they were", () => {
    expect(fitPages({ fit: "Width" })).toEqual([1, 0]);
    expect(withFitPages(base, 1, 1)).toMatchObject({ fit: "Page", fit_pages: null });
    expect(withFitPages(base, 1, 0)).toMatchObject({ fit: "Width", fit_pages: null });
    expect(withFitPages(base, 2, 0)).toMatchObject({ fit: "Page", fit_pages: [2, 0] });
  });

  it("orders pages over then down", () => {
    const down = paginate(job, base).order;
    const over = paginate(job, { ...base, over_then_down: true }).order;
    expect(down[1]).toEqual([1, 0]);
    expect(over[1]).toEqual([0, 1]);
  });

  it("numbers pages and picks first and even headers", () => {
    const s: PageSetup = { ...base, first_page_number: 4, different_first: true, different_odd_even: true, header: ["", "odd", ""], first_header: ["", "first", ""], even_header: ["", "even", ""] };
    expect(pageNumber(s, 2)).toBe(6);
    expect([0, 1, 2].map((i) => pageTexts(s, i).header[1])).toEqual(["first", "odd", "even"]);
  });
});
