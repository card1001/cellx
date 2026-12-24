import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import type { ChartData, ChartLook } from "../api";
import { ChartSvg, type ChartSettings } from "./Chart";

const plain: ChartLook = { series: [null, null], value_axis: {}, x_axis: {} };
const data = (look: Partial<ChartLook> | null): ChartData => ({
  title: "",
  categories: ["a", "b", "c"],
  x_values: null,
  sheet: 0,
  series: [{ name: "A", values: [10, 100, 1000] }, { name: "B", values: [20, 50, 400] }],
  look: look && { ...plain, ...look },
});
const draw = (look: Partial<ChartLook> | null, p: Partial<ChartSettings> = {}, d: Partial<ChartData> = {}) =>
  renderToStaticMarkup(<ChartSvg kind="Column" legend={false} width={400} height={300} data={{ ...data(look), ...d }} {...p} />);
const text = (html: string, t: string) => new RegExp(`<text[^>]*x="([\\d.]+)" y="([\\d.]+)"[^>]*>${t}</text>`).exec(html)!.slice(1).map(Number);
const bars = (html: string) => [...html.matchAll(/<rect x="([\d.]+)" y="([\d.]+)" width="([\d.]+)" height="([\d.]+)"[^>]*data-part="series:(\d):(\d)"/g)].map((m) => m.slice(1).map(Number));

describe("chart formatting on the screen", () => {
  it("draws bars with the gap and overlap of the chart", () => {
    const [first, , , second] = bars(draw({ gap_width: 100, overlap: 0 }));
    // Two bars and a gap as wide as one of them.
    expect(second[0]).toBeCloseTo(first[0] + first[2]);
    const next = bars(draw({ gap_width: 100, overlap: 0 }))[1];
    expect(next[0] - first[0]).toBeCloseTo(3 * first[2]);
    const lapped = bars(draw({ gap_width: 100, overlap: 100 }));
    expect(lapped[3][0]).toBeCloseTo(lapped[0][0]);
  });

  it("spaces powers of ten evenly on a logarithmic axis", () => {
    const html = draw({ value_axis: { log: 10, min: 1, max: 1000 } });
    const y = ["1", "10", "100", "1,000"].map((t) => text(html, t)[1]);
    expect(y[0] - y[1]).toBeCloseTo(y[1] - y[2]);
    const h = bars(html).slice(0, 3).map((b) => b[3]);
    expect(h[1] / h[0]).toBeCloseTo(2);
  });

  it("turns axes around and moves the other one across", () => {
    const [usual, turned] = [draw({}), draw({ value_axis: { reversed: true }, x_axis: { reversed: true } })];
    expect(text(usual, "a")[0]).toBeLessThan(text(usual, "c")[0]);
    expect(text(turned, "a")[0]).toBeGreaterThan(text(turned, "c")[0]);
    expect(text(usual, "0")[0]).toBeLessThan(50);
    expect(text(turned, "0")[0]).toBeGreaterThan(300);
    expect(text(turned, "a")[1]).toBeLessThan(30);
  });

  it("hides axes and gridlines, and draws others", () => {
    const html = draw({ value_axis: { hidden: true, major_grid: { show: false } }, x_axis: { major_grid: { show: true, color: "#123456", dash: "dash" } } });
    expect(html).not.toContain(">1,000</text>");
    expect(html).not.toContain("grid:value");
    expect(html.match(/stroke="#123456"[^>]*stroke-dasharray="4 3"[^>]*data-part="grid:category:major"/g)).toHaveLength(4);
  });

  it("draws markers, dashes and points of a line", () => {
    const html = draw({ series: [{ line: "#111111", dash: "sysDot", symbol: "square", size: 10, points: { 2: { line: "#FF0000", marker: "#00FF00" } } }, null] }, { kind: "Line" });
    expect(html.match(/<rect class="chart-marker"/g)).toHaveLength(3);
    expect(html).toContain('width="14" height="14" fill="#00FF00"');
    expect(html).toMatch(/stroke="#FF0000"[^>]*data-part="series:0:2"/);
    expect(html).toMatch(/stroke="#111111" stroke-width="2.25" stroke-dasharray="2.25 2.25"/);
  });

  it("puts the legend at the side it is set to", () => {
    const at = (place?: string) => text(draw(place ? { legend_position: place } : null, { legend: true }), "B");
    expect(at()[1]).toBeGreaterThan(270);
    expect(at("t")[1]).toBeLessThan(40);
    expect(at("r")[0]).toBeGreaterThan(340);
    expect(at("l")[0]).toBeLessThan(40);
    expect(at("tr")[1]).toBeLessThan(at("r")[1]);
  });

  it("names parts by the whole data when some of it is hidden", () => {
    const html = draw({}, {}, { hidden_series: [0], hidden_points: [1] });
    expect(bars(html).map((b) => b.slice(4))).toEqual([[1, 0], [1, 2]]);
  });

  it("says in labels what is chosen, where it is chosen", () => {
    const labels = (html: string) => [...html.matchAll(/<text class="chart-label" x="([\d.]+)" y="([\d.]+)"[^>]*>([^<]*)</g)].map((m) => [Number(m[1]), Number(m[2]), m[3]] as const);
    const of = (l: object) => ({ series: [{ labels: { value: true, ...l } }, null] });
    expect(labels(draw(of({ series: true, category: true, format: "0.0" }))).map((l) => l[2])).toEqual(["A, a, 10.0", "A, b, 100.0", "A, c, 1000.0"]);
    const y = (place: string) => labels(draw(of({ position: place })))[2][1];
    expect(y("outEnd")).toBeLessThan(y("inEnd"));
    expect(y("inEnd")).toBeLessThan(y("ctr"));
    expect(y("ctr")).toBeLessThan(y("inBase"));
    // Shares of a pie, alone and with a number format.
    const pie = (l: object) => labels(draw(of(l), { kind: "Pie" }, { series: [{ name: "A", values: [1, 1, 2] }] })).map((x) => x[2]);
    expect(pie({ value: false, percent: true })).toEqual(["25%", "25%", "50%"]);
    expect(pie({ value: false, percent: true, format: "0.0%" })).toEqual(["25.0%", "25.0%", "50.0%"]);
    // Labels of one series alone stay with it; turned on for all, the others have the value.
    expect(labels(draw(of({}), { dataLabels: true }))).toHaveLength(6);
  });

  it("draws fonts and areas", () => {
    const html = draw(
      { title: { size: 28, color: "#AA0000", bold: true }, legend: { size: 18 }, value_axis: { text: { color: "#00AA00" }, title: { bold: true } }, chart_area: { fill: "#FFEEDD", line: "#0000AA", line_width: 2 }, plot_area: { fill: "#EEEEEE" } },
      { legend: true, valueAxisTitle: "금액" },
      { title: "제목" },
    );
    expect(html).toMatch(/font-size="28" fill="#AA0000"[^>]*font-weight="bold"[^>]*>제목/);
    expect(html).toMatch(/font-size="22"[^>]*>A</);
    expect(html).toMatch(/fill="#00AA00"[^>]*>0</);
    expect(html).toMatch(/font-weight="bold"[^>]*>금액/);
    expect(html).toContain('width="400" height="300" fill="#FFEEDD"');
    expect(html).toMatch(/class="chart-chart-area" x="1" y="1" width="398" height="298" fill="none" stroke="#0000AA"/);
    expect(html).toMatch(/class="chart-plot-area"[^>]*fill="#EEEEEE"/);
  });
});
