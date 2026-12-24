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
