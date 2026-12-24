import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import type { ChartData } from "../api";
import { CHART_KINDS, ChartSvg, visibleChartData } from "./Chart";
import { axisLevels, kindsFor, levelGroups } from "./PivotChart";

const data: ChartData = {
  title: "",
  categories: ["대구 - A", "부산 - A", "부산 - B", "서울 - A"],
  x_values: null,
  sheet: 0,
  series: [{ name: "합계 : 금액", values: [7, 30, 80, 10] }],
  pivot: { levels: [["대구", "부산", "부산", "서울"], ["A", "A", "B", "A"]] },
};
const texts = (html: string) => [...html.matchAll(/<text[^>]*>([^<]*)<\/text>/g)].map((m) => m[1]);
const draw = (kind: "Column" | "Bar" | "Pie", d = data) => renderToStaticMarkup(<ChartSvg kind={kind} data={d} width={640} height={360} legend={kind === "Pie"} />);

describe("pivot charts", () => {
  it("draws a line of labels for each row field, the outer ones once per group", () => {
    const shown = texts(draw("Column"));
    expect(shown.filter((t) => t === "A")).toHaveLength(3);
    expect(shown.filter((t) => t === "부산")).toHaveLength(1);
    expect(shown.some((t) => t.includes(" - "))).toBe(false);
  });

  it("joins the labels where levels cannot be drawn", () => {
    for (const kind of ["Bar", "Pie"] as const) expect(texts(draw(kind))).toContain("부산 - B");
  });

  it("starts a new group where an outer level changes", () => {
    expect(levelGroups([["a", "a", "b"], ["x", "x", "x"]], 1)).toEqual([{ from: 0, to: 1, text: "x" }, { from: 2, to: 2, text: "x" }]);
  });

  it("leaves hidden points out of every level", () => {
    const seen = visibleChartData({ ...data, hidden_points: [1] }).data;
    expect(axisLevels(seen)).toEqual([["대구", "부산", "서울"], ["A", "B", "A"]]);
  });

  it("offers only the kinds a pivot table can feed", () => {
    expect(kindsFor(CHART_KINDS, { pivot: 3 }).map((k) => k.kind)).toEqual(["Column", "Bar", "Line", "Pie", "Doughnut", "Area", "Radar"]);
    expect(kindsFor(CHART_KINDS, {})).toBe(CHART_KINDS);
  });

  it("draws a chart without points", () => {
    const empty = { ...data, categories: [], series: [{ name: "합계", values: [] }], pivot: { levels: [[], []] } };
    expect(draw("Column", empty)).not.toContain("NaN");
  });
});
