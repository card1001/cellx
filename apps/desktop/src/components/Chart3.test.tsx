import { mkdirSync, writeFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { ChartSvg } from "./Chart";
import { fitText, priceScale, squarify } from "./Chart3";
import type { ChartData, ChartKind } from "../api";

const series = (name: string, values: (number | null)[]) => ({ name, values });
const base = (over: Partial<ChartData>): ChartData => ({ title: "", categories: [], x_values: null, sheet: 0, series: [], ...over });
const days = ["01-05", "01-06", "01-07", "01-08", "01-09", "01-12"];
const volume = series("거래량", [1200, 900, 0, 1500, null, 700]);
const open = series("시가", [100, 104, 103, 103, null, 110]);
const high = series("고가", [106, 107, 105, 112, 111, 114]);
const low = series("저가", [98, 101, 99, 102, 106, 108]);
const close = series("종가", [104, 102, 103, 111, 108, 113]);

/** `CELLX_SVG_OUT=dir` keeps the drawings, to look at them. */
function draw(name: string, kind: ChartKind, data: ChartData, legend = true) {
  const html = renderToStaticMarkup(<ChartSvg kind={kind} data={data} width={480} height={288} legend={legend} dataLabels={name.endsWith("labels")} />);
  const dir = process.env.CELLX_SVG_OUT;
  if (dir) {
    mkdirSync(dir, { recursive: true });
    writeFileSync(`${dir}/${name}.svg`, html.replace("<svg ", '<svg xmlns="http://www.w3.org/2000/svg" '));
  }
  expect(html).not.toContain("NaN");
  return html;
}
const count = (html: string, cls: string) => html.split(`class="${cls}"`).length - 1;

describe("stock charts", () => {
  it("draws high-low lines, up-down bars and volumes", () => {
    const html = draw("vohlc", "StockVohlc", base({ title: "주가", categories: days, series: [volume, open, high, low, close] }));
    expect(count(html, "stock-high-low")).toBe(6);
    // No bar where the open price is blank.
    expect(count(html, "stock-up") + count(html, "stock-down")).toBe(5);
    // A zero volume is a bar of no height; a blank one is none.
    expect(count(html, "stock-volume")).toBe(5);
    draw("ohlc", "StockOhlc", base({ categories: days, series: [open, high, low, close] }));
    draw("vhlc", "StockVhlc", base({ categories: days, series: [volume, high, low, close] }));
    const hlc = draw("hlc-labels", "StockHlc", base({ categories: days, series: [high, low, close] }));
    expect(count(hlc, "stock-close")).toBe(6);
  });

  it("draws lines and says why when the columns do not fit", () => {
    const html = draw("short", "StockOhlc", base({ categories: days, series: [high, low, close], note: "stock_count" }));
    expect(count(html, "stock-high-low")).toBe(0);
    expect(count(html, "chart-note")).toBe(1);
    expect(draw("order", "StockHlc", base({ categories: days, series: [low, high, close], note: "stock_order" }))).toContain("열 순서");
  });

  it("does not start a price axis at zero when the prices are far from it", () => {
    expect(priceScale(98, 114).min).toBeGreaterThan(80);
    expect(priceScale(10, 114).min).toBe(0);
    expect(priceScale(-5, 5).min).toBeLessThanOrEqual(-5);
    const flat = priceScale(7, 7);
    expect(flat.max).toBeGreaterThan(flat.min);
  });
});

describe("funnel charts", () => {
  it("centres a bar for each value and none for blanks", () => {
    const data = base({ title: "인원", categories: ["방문", "가입", "문의", "결제", "재구매"], series: [series("인원", [1000, 420, null, 80, 0])], note: "negative" });
    const html = draw("funnel-labels", "Funnel", data, false);
    expect(count(html, "funnel-bar")).toBe(4);
    const bars = [...html.matchAll(/class="funnel-bar" x="([\d.]+)" y="[\d.]+" width="([\d.]+)"/g)].map((m) => [Number(m[1]) + Number(m[2]) / 2, Number(m[2])]);
    expect(new Set(bars.map((b) => Math.round(b[0]))).size).toBe(1);
    expect(bars[1][1] / bars[0][1]).toBeCloseTo(0.42);
    draw("funnel-empty", "Funnel", base({ categories: ["a"], series: [series("x", [0])] }));
  });
});

describe("treemaps", () => {
  it("lays out areas in proportion, inside the box", () => {
    const box = { x: 10, y: 20, w: 600, h: 400 };
    const values = [6, 6, 4, 3, 2, 2, 1];
    const rects = squarify(values, box);
    rects.forEach((r, i) => {
      expect(r.w * r.h).toBeCloseTo((values[i] / 24) * 240000);
      expect(r.x).toBeGreaterThanOrEqual(10);
      expect(r.x + r.w).toBeLessThanOrEqual(610.001);
      expect(r.y + r.h).toBeLessThanOrEqual(420.001);
      expect(Math.max(r.w / r.h, r.h / r.w)).toBeLessThan(3);
    });
    expect(squarify([], box)).toEqual([]);
    expect(squarify([5], box)).toEqual([box]);
  });

  it("shortens labels to their boxes", () => {
    expect(fitText("서울", 100, 11)).toBe("서울");
    expect(fitText("대한민국 서울특별시", 50, 11)).toMatch(/…$/);
    expect(fitText("서울", 5, 11)).toBeNull();
  });

  it("nests three levels and colours by the top group", () => {
    const city = (label: string, value: number) => ({ label, value });
    const tree = [
      { label: "아시아", value: 110, children: [{ label: "한국", value: 70, children: [city("서울특별시", 50), city("부산", 20)] }, { label: "일본", value: 40, children: [city("도쿄", 40)] }] },
      { label: "유럽", value: 60, children: [city("런던", 35), city("파리", 24), city("아주 긴 이름의 작은 도시 하나", 1)] },
      { label: "", value: 20 },
      { label: "", value: 5, others: 7 },
    ];
    const html = draw("treemap-labels", "Treemap", base({ title: "매출", tree }));
    expect(count(html, "treemap-leaf")).toBe(8);
    expect(html).toContain("아시아");
    expect(html).toContain("(비어 있음)");
    expect(html).toContain('fill="#4472C4"');
    expect(html).toContain('fill="#ED7D31"');
    draw("treemap-empty", "Treemap", base({ tree: [] }));
  });
});
