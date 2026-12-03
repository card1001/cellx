import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { ChartSvg, visibleChartData } from "./Chart";
import type { ChartData } from "../api";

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
