import { expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import type { PageSetup } from "../api";
import { PageView, paginate, type PrintJob } from "./Print";

it("a cell's text stays out of the row's height", () => {
  const cells = new Map([["1:1", { r: 1, c: 1, text: "큰 글꼴", style: { underline: true } }]]);
  const job = { title: "s", file: "f", r0: 1, c0: 1, r1: 2, c1: 1, colWidth: () => 100, rowHeight: () => 12, cells, merges: [], font: ["맑은 고딕", 11], charts: [], pictures: [] } as unknown as PrintJob;
  const setup = { sheet: 0, landscape: false, fit: "None", gridlines: true, headings: true, title_rows: null, row_breaks: [], col_breaks: [], page_numbers: false, print_area: null, header: ["", "", ""], footer: ["", "", ""] } as PageSetup;
  const html = renderToStaticMarkup(<PageView job={job} setup={setup} pag={paginate(job, setup)} index={0} />);
  // Text directly in a td or a row heading would stretch the row past its height.
  expect(html).toMatch(/<td[^>]*><div class="print-cell"[^>]*><span style="text-decoration:underline">큰 글꼴<\/span><\/div><\/td>/);
  expect(html).toMatch(/<th><div class="print-cell"[^>]*><span>1<\/span><\/div><\/th>/);
});

it("data bars and icons of conditional formats are printed", () => {
  const bar = (value: number, axis: number, show_value = true) => ({ bar: { value, axis, color: "#63be7b", negative: "#ff0000", gradient: true, show_value } });
  const icon = { icon: { name: "star", color: "#f5b301", count: 2, max: 3, show_value: false } };
  const cell = (r: number, text: string, style: object) => [`${r}:1`, { r, c: 1, text, numeric: true, style }] as const;
  const cells = new Map([cell(1, "70", bar(0.7, 0.2)), cell(2, "-5", bar(0, 0.2, false)), cell(3, "3", icon), cell(4, "9", {})]);
  const job = { title: "s", file: "f", r0: 1, c0: 1, r1: 4, c1: 1, colWidth: () => 104, rowHeight: () => 20, cells, merges: [], font: ["맑은 고딕", 11], charts: [], pictures: [] } as unknown as PrintJob;
  const setup = { sheet: 0, landscape: false, fit: "None", gridlines: false, headings: false, title_rows: null, row_breaks: [], col_breaks: [], page_numbers: false, print_area: null, header: ["", "", ""], footer: ["", "", ""] } as PageSetup;
  const page = <PageView job={job} setup={setup} pag={paginate(job, setup)} index={0} />;
  const html = renderToStaticMarkup(<>{page}{page}</>);
  const rows = html.split("<tr").slice(1, 5);
  // From the axis at 20% to the value at 70% of the 100 px inside the cell.
  expect(rows[0]).toMatch(/<rect x="22" y="2" width="49.99[0-9]*|<rect x="22" y="2" width="50"/);
  expect(rows[0]).toContain("70</span>");
  expect(rows[1]).toContain('stop-color="#ff0000"');
  expect(rows[1]).not.toContain("-5");
  expect(rows[2].match(/<text/g)).toHaveLength(3);
  expect(rows[2]).not.toContain("3</span>");
  expect(rows[3]).not.toContain("<svg");
  // Two pages in one document must not share a gradient.
  const ids = [...html.matchAll(/<linearGradient id="([^"]+)"/g)].map((m) => m[1]);
  expect(new Set(ids).size).toBe(4);
});
