import { describe, expect, it } from "vitest";
import type { PageSetup } from "../api";
import { marginPreset, pageCss, pageSize, paginate, type PrintJob } from "./Print";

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
    expect(pageCss(base)).toBe("@page { size: 8.268in 11.693in; margin: 0.75in 0.7in 0.75in 0.7in; }");
  });

  it("uses the file's paper and margins", () => {
    const s: PageSetup = { ...base, paper_size: 1, margins: { left: 0.25, right: 0.25, top: 0.75, bottom: 0.75, header: 0.3, footer: 0.3 } };
    expect(pageSize(s)).toEqual({ w: 768, h: 912 });
    expect(marginPreset(s)).toBe("좁게");
    expect(marginPreset({ margins: { left: 0.3, right: 0.3, top: 0.5, bottom: 0.5, header: 0.2, footer: 0.2 } })).toBe("");
    expect(pageCss({ ...s, landscape: true })).toBe("@page { size: 11in 8.5in; margin: 0.75in 0.25in 0.75in 0.25in; }");
  });

  it("scales the pages when not fitting", () => {
    const job = { r0: 1, r1: 200, c0: 1, c1: 3, colWidth: () => 100, rowHeight: () => 20 } as unknown as PrintJob;
    const full = paginate(job, base);
    const half = paginate(job, { ...base, scale: 50 });
    expect(half.scale).toBe(0.5);
    expect(half.rowPages.length).toBeLessThan(full.rowPages.length);
  });
});
