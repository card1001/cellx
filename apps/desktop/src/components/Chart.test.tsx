import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { ChartSvg, chartSettings, stackSpans, visibleChartData } from "./Chart";
import type { Chart, ChartData } from "../api";

const data: ChartData = {
  title: "매출과 이익률",
  categories: ["1월", "2월", "3월"],
  x_values: null,
  sheet: 0,
  series: [
    { name: "매출", values: [1200, 1500, 1800] },
    { name: "이익률", values: [12, 15, 18] },
  ],
};

describe("combo chart renderer", () => {
  it("renders a column series and a line series with a right secondary axis", () => {
    const html = renderToStaticMarkup(
      <ChartSvg
        kind="Column"
        data={data}
        width={640}
        height={360}
        legend
        seriesKinds={[null, "Line"]}
        secondaryAxisSeries={[1]}
        secondaryAxisMin={0}
        secondaryAxisMax={20}
      />,
    );
    expect(html).toContain("<rect");
    expect(html).toContain("<path");
    expect(html).toContain("매출");
    expect(html).toContain("이익률");
    // Right-side axis labels include the explicitly configured upper bound.
    expect(html).toContain(">20</text>");
  });

  it("keeps the original chart type when no per-series overrides exist", () => {
    const html = renderToStaticMarkup(
      <ChartSvg kind="Line" data={data} width={640} height={360} legend={false} />,
    );
    expect(html).toContain("<path");
    expect((html.match(/<rect/g) ?? []).length).toBe(1);
  });
});

describe("hidden rows and columns", () => {
  it("leaves out hidden points and series and keeps per-series settings with their series", () => {
    const d: ChartData = {
      title: "",
      categories: ["a", "b", "c"],
      x_values: null,
      series: [
        { name: "x", values: [1, 3, 5] },
        { name: "y", values: [2, 4, 6] },
        { name: "z", values: [7, 8, 9] },
      ],
      sheet: 0,
      hidden_series: [0],
      hidden_points: [1],
    };
    const v = visibleChartData(d, [null, "Line", "Area"], [2]);
    expect(v.data.categories).toEqual(["a", "c"]);
    expect(v.data.series.map((s) => s.name)).toEqual(["y", "z"]);
    expect(v.data.series[1].values).toEqual([7, 9]);
    expect(v.seriesKinds).toEqual(["Line", "Area"]);
    expect(v.secondaryAxisSeries).toEqual([1]);
    const html = renderToStaticMarkup(<ChartSvg kind="Column" data={d} width={400} height={300} legend />);
    expect(html).not.toContain(">b</text>");
    expect(html).toContain(">z</text>");
    expect(html).not.toContain(">x</text>");
  });

  it("returns data with nothing hidden unchanged", () => {
    expect(visibleChartData(data).data).toBe(data);
  });
});

describe("stacked charts", () => {
  const d: ChartData = {
    title: "", categories: ["a", "b"], x_values: null, sheet: 0,
    series: [{ name: "x", values: [30, -10] }, { name: "y", values: [10, 30] }, { name: "z", values: [60, null] }],
  };
  const rects = (html: string) =>
    [...html.matchAll(/<rect x="([\d.]+)" y="([\d.]+)" width="([\d.]+)" height="([\d.]+)" fill="#(?!fff)/g)].map((m) => m.slice(1).map(Number));

  it("piles up positive and negative bars apart", () => {
    const values = d.series.map((s) => s.values);
    expect(stackSpans(values, false, true)).toEqual([
      [{ from: 0, to: 30 }, { from: 0, to: -10 }],
      [{ from: 30, to: 40 }, { from: 0, to: 30 }],
      [{ from: 40, to: 100 }, null],
    ]);
    expect(stackSpans(values, true, true)[1]).toEqual([{ from: 0.3, to: 0.4 }, { from: 0, to: 0.75 }]);
    // Lines and areas add everything up.
    expect(stackSpans(values, false, false)[1][1]).toEqual({ from: -10, to: 20 });
    expect(stackSpans([[0], [0]], true, true)).toEqual([[{ from: 0, to: 0 }], [{ from: 0, to: 0 }]]);
  });

  it("draws one bar per category, each part on top of the last", () => {
    const html = renderToStaticMarkup(<ChartSvg kind="Column" data={d} width={640} height={360} legend={false} grouping="Stacked" />);
    const [xa, , ya] = rects(html);
    expect(ya[0]).toBe(xa[0]);
    expect(ya[1] + ya[3]).toBeCloseTo(xa[1]);
    expect(html).toContain(">100</text>");
  });

  it("scales a 100% chart to 100% and labels it with the values", () => {
    // Seven equal shares add up to a little more than 1 in floating point.
    const many: ChartData = { ...d, categories: ["a"], series: Array.from({ length: 7 }, (_, i) => ({ name: `s${i}`, values: [0.1] })) };
    const html = renderToStaticMarkup(<ChartSvg kind="Bar" data={many} width={640} height={360} legend={false} grouping="Percent" dataLabels />);
    expect(html).toContain(">100%</text>");
    expect(html).not.toContain(">120%</text>");
    expect((html.match(/>0\.1<\/text>/g) ?? []).length).toBe(7);
  });

  it("stacks only the series of the chart's own kind", () => {
    const html = renderToStaticMarkup(<ChartSvg kind="Column" data={d} width={640} height={360} legend={false} grouping="Stacked" seriesKinds={[null, null, "Line"]} secondaryAxisSeries={[2]} />);
    expect(rects(html).length).toBe(4);
    expect(html).toContain(">40</text>");
    expect(html).toContain(">60</text>");
  });

  it("ignores the grouping for kinds that cannot be stacked", () => {
    const html = (g: "Clustered" | "Percent") => renderToStaticMarkup(<ChartSvg kind="Scatter" data={d} width={640} height={360} legend={false} grouping={g} />);
    expect(html("Percent")).toBe(html("Clustered"));
  });
});

describe("labels and axis titles", () => {
  it("draws the value of every point only when asked", () => {
    const at = (kind: "Column" | "Line" | "Area" | "Pie" | "Doughnut", dataLabels: boolean) =>
      (renderToStaticMarkup(<ChartSvg kind={kind} data={data} width={640} height={360} legend={false} dataLabels={dataLabels} />).match(/chart-label/g) ?? []).length;
    expect(at("Column", false)).toBe(0);
    expect(at("Column", true)).toBe(6);
    expect(at("Line", true)).toBe(6);
    expect(at("Area", true)).toBe(6);
    expect(at("Pie", true)).toBe(3);
    expect(at("Doughnut", true)).toBe(3);
  });

  it("turns the title of the vertical axis, which is the category axis of a bar chart", () => {
    const html = (kind: "Column" | "Bar") => renderToStaticMarkup(<ChartSvg kind={kind} data={data} width={640} height={360} legend={false} categoryAxisTitle="월" valueAxisTitle="원" />);
    expect(html("Column")).toMatch(/rotate\(-90[^>]*>원</);
    expect(html("Bar")).toMatch(/rotate\(-90[^>]*>월</);
  });

  it("passes every setting of a chart to the renderer", () => {
    const c: Chart = {
      id: 1, sheet: 0, kind: "Column", title: "", range: "A1:B2", series_in_rows: false, legend: true, series_kinds: [null, "Line"],
      secondary_axis_series: [1], grouping: "Percent", data_labels: true, category_axis_title: "x", value_axis_title: "y",
      anchor: { row: 1, col: 1, dx: 0, dy: 0, width: 1, height: 1 },
    };
    expect(chartSettings(c)).toMatchObject({ seriesKinds: [null, "Line"], secondaryAxisSeries: [1], grouping: "Percent", dataLabels: true, categoryAxisTitle: "x", valueAxisTitle: "y" });
  });
});
