import { describe, expect, it } from "vitest";
import { cardFilterNotice, dashboardSvg, exportItem, fitText, gridRows, PAGE_HEIGHT, type ExportItem } from "./dashboardExport";

const card = (span: number, title = "매출", value = "₩1,000"): ExportItem =>
  exportItem({ span, widget: { type: "chart", chart_id: 0 } }, { type: "card", title, value: 1000, text: value });

describe("dashboard export", () => {
  it("names the columns with incompatible types or only partially filtered aggregates", () => {
    const notice = cardFilterNotice({
      type: "card", value: 10, text: "10", title: "Sales",
      mismatched_filters: ["day"], partial_filters: ["customers[region]"],
    });
    expect(notice).toContain("필터 미적용 (열 형식이 맞지 않음) · day");
    expect(notice).toContain("필터 일부 적용 (customers[region])");
  });

  it("prints escaped filter summaries and distinguishes unfiltered widgets on every page", () => {
    const pivot = exportItem({ span: 4, widget: { type: "pivot", pivot_id: 1 } }, { type: "pivot", title: "지역", cells: [] });
    const pages = dashboardSvg("d", Array.from({ length: 20 }, () => pivot), PAGE_HEIGHT, [
      { type: "values", column: "client", values: ["A&B", "<x>"] },
      { type: "range", kind: "date", column: "sold", to: "2026-01-01" },
    ]);
    expect(pages.length).toBeGreaterThan(1);
    for (const page of pages) {
      expect(page.svg).toContain("client · A&amp;B, &lt;x&gt;");
      expect(page.svg).toContain("sold ·  ~ 2026-01-01");
      expect(page.svg).toContain("필터 미적용");
    }
  });

  it("treats empty selections and open ranges like a dashboard without filters", () => {
    const pivot = exportItem({ span: 4, widget: { type: "pivot", pivot_id: 1 } }, { type: "pivot", title: "지역", cells: [] });
    expect(dashboardSvg("d", [pivot], Infinity, [
      { type: "values", column: "city", values: [] },
      { type: "range", kind: "number", column: "price", from: null, to: null },
    ])).toEqual(dashboardSvg("d", [pivot]));
  });

  it("packs items into rows of four columns as the grid does", () => {
    const rows = gridRows([card(2), card(1), card(2), card(4), card(1)]);
    expect(rows.map((r) => r.cells.map((c) => [c.col, c.span]))).toEqual([[[0, 2], [2, 1]], [[0, 2]], [[0, 4]], [[0, 1]]]);
  });

  it("draws the name, cards and pivot cells, with text escaped", () => {
    const pivot = exportItem({ span: 4, widget: { type: "pivot", pivot_id: 1 } }, { type: "pivot", title: "지역", cells: [["A<B", "1&2"]] });
    const [page, ...rest] = dashboardSvg("영업 <현황>", [card(1), pivot]);
    expect(rest).toHaveLength(0);
    expect(page.svg).toContain("영업 &lt;현황&gt;");
    expect(page.svg).toContain("₩1,000");
    expect(page.svg).toContain("A&lt;B");
    expect(page.svg).toContain("1&amp;2");
    expect(page.height).toBe(40 + 96 + 12 + (24 + 20 + 22) + 16);
  });

  it("draws a chart inside its cell", () => {
    const chart = exportItem(
      { span: 2, widget: { type: "chart", chart_id: 1 } },
      { type: "chart", title: "추이", chart_id: 1 },
      { kind: "Column", legend: false } as never,
      { title: "", categories: ["1월"], series: [{ name: "매출", values: [3] }] } as never,
    );
    const [page] = dashboardSvg("d", [chart]);
    expect(page.svg).toContain('<svg x="28" y="76" width="');
    expect(page.svg).toContain("1월");
  });

  it("breaks pages between rows", () => {
    const items = Array.from({ length: 20 }, () => card(4));
    const pages = dashboardSvg("d", items, PAGE_HEIGHT);
    expect(pages.length).toBeGreaterThan(1);
    expect(pages.every((p) => p.height === PAGE_HEIGHT)).toBe(true);
    expect(pages.map((p) => p.svg.split("₩1,000").length - 1).reduce((a, b) => a + b, 0)).toBe(20);
  });

  it("shortens text that does not fit", () => {
    expect(fitText("abc", 100, 12)).toBe("abc");
    expect(fitText("가나다라마바사", 40, 12)).toBe("가나…");
  });
});
