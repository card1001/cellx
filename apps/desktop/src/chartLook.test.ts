import { describe, expect, it } from "vitest";
import type { ChartData } from "./api";
import { axisFormat, fixedScale, SERIES_COLORS, seriesPaint, visibleLook } from "./chartLook";

const data: ChartData = {
  title: "",
  categories: ["a", "b", "c"],
  x_values: null,
  sheet: 0,
  series: [
    { name: "A", values: [1, 2, 3] },
    { name: "B", values: [1, 2, 3] },
  ],
  look: {
    series: [{ fill: "#C00000", line: "#000000", line_width: 2, points: { 1: { fill: "#00B050" } } }, null],
    value_axis: {},
    x_axis: {},
  },
};

describe("colors of a file", () => {
  it("are used for series and points, and the default ones elsewhere", () => {
    expect(seriesPaint(data, 0, "Column")).toEqual({ color: "#C00000", outline: "#000000", width: 2 });
    expect(seriesPaint(data, 0, "Column", 1).color).toBe("#00B050");
    expect(seriesPaint(data, 0, "Column", 2).color).toBe("#C00000");
    expect(seriesPaint(data, 1, "Column").color).toBe(SERIES_COLORS[1]);
    expect(seriesPaint({ ...data, look: null }, 0, "Pie", 2).color).toBe(SERIES_COLORS[2]);
  });

  it("come from the line of line charts and the markers of scatter charts", () => {
    const lines: ChartData = { ...data, look: { series: [{ line: "none", marker: "#112233" }, { line: "#445566", marker: "none" }], value_axis: {}, x_axis: {} } };
    expect(seriesPaint(lines, 0, "Line").color).toBe("none");
    expect(seriesPaint(lines, 0, "Scatter").color).toBe("#112233");
    expect(seriesPaint(lines, 1, "Scatter").color).toBe("#445566");
  });

  it("stay with their series and points when others are hidden", () => {
    const look = visibleLook(data.look, [0], new Set([0]));
    expect(look?.series).toEqual([{ ...data.look!.series[0], points: { 0: { fill: "#00B050" } } }]);
    expect(visibleLook(null, [0], new Set())).toBeNull();
  });
});

describe("axis scale of a file", () => {
  const auto = { min: 0, max: 200, step: 50 };
  const step = (span: number) => span / 5;
  it("replaces the automatic bounds and step", () => {
    expect(fixedScale(auto, undefined, step)).toBe(auto);
    expect(fixedScale(auto, {}, step)).toEqual(auto);
    expect(fixedScale(auto, { min: 20, max: 170, step: 30 }, step)).toEqual({ min: 20, max: 170, step: 30 });
    expect(fixedScale(auto, { min: 100 }, step)).toEqual({ min: 100, max: 200, step: 20 });
    expect(fixedScale(auto, { min: 300 }, step)).toBe(auto);
    expect(fixedScale(auto, { step: 0.001 }, step).step).toBe(50);
  });
});

describe("axis number formats", () => {
  const f = (code: string, v: number) => axisFormat(code)?.(v);
  it("draws plain numbers, percentages, currencies and units", () => {
    expect(f("#,##0", 1234567.8)).toBe("1,234,568");
    expect(f("0.00", -1.5)).toBe("-1.50");
    expect(f("0.0#", 2)).toBe("2.0");
    expect(f("0%", 0.25)).toBe("25%");
    expect(f('#,##0"원"', 20000)).toBe("20,000원");
    expect(f("[$₩-412]#,##0", 500)).toBe("₩500");
    expect(f('#,##0,"천"', 1500000)).toBe("1,500천");
    expect(f("#,##0;[Red](#,##0)", -30)).toBe("(30)");
    expect(f('0;-0;"없음"', 0)).toBe("없음");
    expect(f("0", -0.2)).toBe("0");
  });
  it("leaves other formats to the default", () => {
    for (const code of ["yyyy-mm-dd", "0.00E+00", "# ?/?", "[>100]0;0.0", "@", "000", ""]) expect(axisFormat(code)).toBeNull();
  });
});
