import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { boxScale } from "./BubbleBox";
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

describe("radar, histogram and waterfall charts", () => {
  const draw = (d: ChartData, more: Partial<React.ComponentProps<typeof ChartSvg>> & { kind: Chart["kind"] }) =>
    renderToStaticMarkup(<ChartSvg data={d} width={480} height={288} legend {...more} />);
  const radar: ChartData = {
    title: "평가", categories: ["속도", "가격", "품질", "지원"], x_values: null, sheet: 0,
    series: [{ name: "A", values: [4, 3, 5, 2] }, { name: "B", values: [2, null, 4, 3] }],
  };

  it("draws a radar with a closed line for each series and a ring for each tick", () => {
    const html = draw(radar, { kind: "Radar", dataLabels: true });
    const lines = [...html.matchAll(/class="radar-series" d="([^"]*)"/g)].map((m) => m[1]);
    expect(lines).toHaveLength(2);
    expect(lines[0]).toMatch(/Z$/);
    expect(lines[0].match(/[ML]/g)).toHaveLength(4);
    // A blank breaks the line, and the last point still joins the first.
    expect(lines[1]).not.toMatch(/Z$/);
    expect(lines[1].match(/M/g)).toHaveLength(2);
    expect(html.match(/radar-ring/g)).toHaveLength(6);
    expect(html.match(/chart-label/g)).toHaveLength(7);
    // The first spoke points up: its label is centred above the middle.
    expect(html).toMatch(/<text x="240" [^>]*text-anchor="middle"[^>]*>속도</);
    expect(html).not.toContain("NaN");
  });

  it("draws the bins of a histogram without gaps", () => {
    const d: ChartData = { title: "", categories: ["[0, 10]", "(10, 20]", "(20, 30]"], x_values: null, sheet: 0, series: [{ name: "점수", values: [2, 5, 1] }] };
    const bars = [...draw(d, { kind: "Histogram", legend: false }).matchAll(/<rect x="([\d.]+)" y="[\d.]+" width="([\d.]+)"[^>]*stroke="#fff"/g)].map((m) => [Number(m[1]), Number(m[2])]);
    expect(bars).toHaveLength(3);
    expect(bars[0][0] + bars[0][1]).toBeCloseTo(bars[1][0], 6);
    expect(bars[1][0] + bars[1][1]).toBeCloseTo(bars[2][0], 6);
  });

  it("floats the bars of a waterfall and colors rises, falls and totals", () => {
    const d: ChartData = {
      title: "", categories: ["시작", "비용", "숨김", "끝"], x_values: null, sheet: 0, hidden_points: [2],
      series: [{ name: "금액", values: [100, -30, 5, 70] }],
      waterfall: [{ from: 0, to: 100, total: false }, { from: 100, to: 70, total: false }, { from: 70, to: 70, total: false }, { from: 0, to: 70, total: true }],
    };
    const html = draw(d, { kind: "Waterfall", waterfallColors: { up: "#00aa00", down: "#aa0000", total: "#0000aa" }, dataLabels: true });
    const bar = (color: string) => {
      const m = html.match(new RegExp(`<rect x="[\\d.]+" y="([\\d.]+)" width="[\\d.]+" height="([\\d.]+)" fill="${color}"`))!;
      return { top: Number(m[1]), bottom: Number(m[1]) + Number(m[2]) };
    };
    const [up, down, total] = [bar("#00aa00"), bar("#aa0000"), bar("#0000aa")];
    expect(down.top).toBeCloseTo(up.top, 6);
    expect(down.bottom).toBeCloseTo(total.top, 6);
    expect(total.bottom).toBeCloseTo(up.bottom, 6);
    expect(html.match(/waterfall-link/g)).toHaveLength(2);
    expect(html).toContain(">-30</text>");
    for (const name of ["증가", "감소", "총계"]) expect(html).toContain(`>${name}</text>`);
    expect(html).not.toContain("숨김");
  });
});

describe("bubble and box charts", () => {
  const draw = (d: ChartData, more: Partial<React.ComponentProps<typeof ChartSvg>> & { kind: Chart["kind"] }) =>
    renderToStaticMarkup(<ChartSvg data={d} width={480} height={288} legend {...more} />);

  it("sizes bubbles by area and leaves out negative and blank sizes", () => {
    const d: ChartData = {
      title: "", categories: ["1", "2", "3", "4"], x_values: [1, 2, 3, 4], sheet: 0,
      series: [{ name: "A", values: [10, -20, 30, 15], sizes: [5, -3, null, 20] }],
    };
    const r = [...draw(d, { kind: "Bubble", dataLabels: true }).matchAll(/class="bubble"[^>]* r="([\d.]+)"/g)].map((m) => Number(m[1]));
    expect(r).toHaveLength(2);
    expect(r[1] / r[0]).toBeCloseTo(2, 6);
  });

  it("draws boxes, whiskers, medians, means and outliers, below zero too", () => {
    const box = (q1: number, outliers: number[]) => ({ q1, median: q1 + 1, q3: q1 + 4, mean: q1 + 2, low: q1 - 2, high: q1 + 6, outliers });
    const d: ChartData = {
      title: "", categories: ["가", "나"], x_values: null, sheet: 0,
      series: [{ name: "A", values: [1, -9] }, { name: "B", values: [3, null] }],
      boxes: [[box(0, [20]), box(-10, [])], [box(2, [-15, 18]), null]],
    };
    const html = draw(d, { kind: "BoxPlot" });
    expect(html.match(/box-body/g)).toHaveLength(3);
    expect(html.match(/box-median/g)).toHaveLength(3);
    expect(html.match(/box-mean/g)).toHaveLength(3);
    expect(html.match(/box-outlier/g)).toHaveLength(3);
    expect(html).toContain(">가</text>");
    expect(html).not.toContain("NaN");
    expect(html).not.toMatch(/height="-/);
  });

  it("names the boxes of one group by their series, on the file's axis", () => {
    const one = { q1: 1, median: 2, q3: 3, mean: 2, low: 0, high: 4, outliers: [] };
    const d: ChartData = { title: "", categories: [""], x_values: null, sheet: 0, series: [{ name: "국어", values: [2] }], boxes: [[one]] };
    expect(draw(d, { kind: "BoxPlot", legend: false })).toContain(">국어</text>");
    expect(boxScale(1000, 1010)).toEqual({ min: 1000, max: 1010, step: 2 });
    expect(boxScale(-40, 30)).toEqual({ min: -40, max: 40, step: 20 });
  });
});

describe("formatting of an xlsx file", () => {
  const look = {
    series: [{ fill: "#C00000", points: { 1: { fill: "#00B050" } } }, { line: "#123456", line_width: 4 }],
    value_axis: { min: 1000, max: 1600, step: 200, format: '#,##0"원"' },
    x_axis: {},
  };
  it("colors bars, points, lines and the legend, and cuts off what is out of the scale", () => {
    const html = renderToStaticMarkup(<ChartSvg kind="Column" data={{ ...data, look }} width={640} height={360} legend dataLabels seriesKinds={[null, "Line"]} secondaryAxisSeries={[1]} />);
    expect(html).toContain('fill="#C00000"');
    expect(html).toContain('fill="#00B050"');
    expect(html).toContain('stroke="#123456" stroke-width="4"');
    expect(html).not.toContain("#4472C4");
    for (const t of ["1,000원", "1,200원", "1,600원"]) expect(html).toContain(t);
    expect(html).not.toContain("1,800원");
    expect(html).toContain('class="chart-clip"');
  });
  it("draws a chart without it as before", () => {
    const html = renderToStaticMarkup(<ChartSvg kind="Column" data={data} width={640} height={360} legend />);
    expect(html).toContain("#4472C4");
    expect(html).not.toContain("chart-clip");
  });
});
