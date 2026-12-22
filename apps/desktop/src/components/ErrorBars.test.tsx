import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { ChartSvg, visibleChartData } from "./Chart";
import { errorEnds } from "./ErrorBars";
import type { ChartData, DrawnErrorBars } from "../api";

const bars = (over: Partial<DrawnErrorBars> = {}): DrawnErrorBars => ({ series: 0, x: false, cap: true, center: null, plus: [2, 3, 4], minus: [2, 3, 4], ...over });

const data = (values: number[], error_bars: DrawnErrorBars[], x_values: number[] | null = null): ChartData => ({
  title: "",
  categories: ["1월", "2월", "3월"],
  x_values,
  sheet: 0,
  series: [{ name: "매출", values }],
  error_bars,
});

const svg = (kind: "Column" | "Bar" | "Line" | "Area" | "Scatter" | "Bubble" | "Pie", d: ChartData) =>
  renderToStaticMarkup(<ChartSvg kind={kind} data={d} width={480} height={288} legend />);

/** The ends of the path of each error bar, along the value direction `V` or `H`. */
const reach = (html: string, step: "V" | "H") =>
  [...html.matchAll(/class="error-bar" d="([^"]+)"/g)].map((m) => [...m[1].matchAll(new RegExp(`${step}(-?[\\d.]+)`, "g"))].map((n) => Number(n[1])));

describe("error bars", () => {
  it("centres on the point, or on the mean for a standard deviation", () => {
    expect(errorEnds(bars(), 1, 10)).toEqual({ c: 10, plus: 13, minus: 7 });
    expect(errorEnds(bars({ center: 5, minus: [null, null, null] }), 1, 10)).toEqual({ c: 5, plus: 8, minus: null });
  });

  it("draws them on column, bar, line, area, scatter and bubble charts", () => {
    for (const kind of ["Column", "Bar", "Line", "Area"] as const) {
      const html = svg(kind, data([10, 20, 30], [bars()]));
      expect(reach(html, kind === "Bar" ? "H" : "V")).toHaveLength(3);
    }
    const scatter = svg("Scatter", data([10, 20, 30], [bars(), bars({ x: true })], [1, 2, 3]));
    expect(reach(scatter, "V")).toHaveLength(6);
    const bubble = data([10, 20, 30], [bars(), bars({ x: true })], [1, 2, 3]);
    bubble.series[0].sizes = [1, 2, 3];
    expect(svg("Bubble", bubble).match(/class="error-bar"/g)).toHaveLength(6);
    expect(svg("Pie", data([10, 20, 30], [bars()]))).not.toContain("error-bar");
  });

  it("widens the value axis and the X axis to their ends", () => {
    expect(svg("Column", data([10, 20, 30], [bars({ plus: [0, 0, 100] })]))).toContain(">150</text>");
    expect(svg("Column", data([-10, -20, -30], [bars({ minus: [0, 0, 100] })]))).toContain(">-150</text>");
    expect(svg("Scatter", data([1, 2, 3], [bars({ x: true, plus: [0, 0, 97] })], [1, 2, 3]))).toContain(">100</text>");
  });

  it("starts at the top of a stacked segment", () => {
    const d = data([10, 20, 30], [bars({ series: 1, plus: [5, 5, 5], minus: [null, null, null] })]);
    d.series.push({ name: "비용", values: [10, 20, 30] });
    const html = renderToStaticMarkup(<ChartSvg kind="Column" data={d} width={480} height={288} legend grouping="Stacked" />);
    const tops = [...html.matchAll(/<rect x="[\d.]+" y="([\d.]+)"[^>]*fill="#ED7D31"/g)].map((m) => Number(m[1]));
    const starts = [...html.matchAll(/class="error-bar" d="M[\d.]+,([\d.]+)V/g)].map((m) => Number(m[1]));
    expect(starts).toHaveLength(3);
    starts.forEach((y, i) => expect(y).toBeCloseTo(tops[i]));
  });

  it("leaves hidden series and points out", () => {
    const d = { ...data([10, 20, 30], [bars(), bars({ series: 1 })]), hidden_points: [1], hidden_series: [0] };
    d.series.push({ name: "비용", values: [1, 2, 3] });
    const seen = visibleChartData(d).data.error_bars!;
    expect(seen).toHaveLength(1);
    expect(seen[0]).toMatchObject({ series: 0, plus: [2, 4] });
  });
});
