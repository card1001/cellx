import { describe, expect, it } from "vitest";
import type { Chart, ChartKind } from "./api";
import { hasLog, hasOverlap, hasPointFormat, hasScale, parsePart, partFor, labelPlaces, themeSwatches, withAxis, withGrid, withLabelPart, withSeries } from "./chartFormat";

const chart = (kind: ChartKind, more: Partial<Chart> = {}) => ({ id: 1, sheet: 0, kind, title: "", range: "A1:B3", series_in_rows: false, legend: true, ...more }) as Chart;

describe("chart format", () => {
  it("finds the part under a double click", () => {
    expect(parsePart("series:2:5")).toEqual({ type: "series", series: 2, point: 5 });
    expect(parsePart("series:0")).toEqual({ type: "series", series: 0, point: undefined });
    expect(parsePart("grid:value:major")).toEqual({ type: "axis", axis: "value" });
    expect(parsePart("legend")).toEqual({ type: "legend" });
    expect(parsePart(null)).toBeNull();
  });

  it("offers only what a kind can use", () => {
    expect(partFor(chart("StockHlc"), { type: "series", series: 0 })).toEqual({ type: "axis", axis: "value" });
    expect(partFor(chart("Pie"), { type: "axis", axis: "value" })).toEqual({ type: "series", series: 0 });
    expect(partFor(chart("Histogram"), { type: "series", series: 0, point: 3 })).toEqual({ type: "series", series: 0 });
    expect(partFor(chart("Funnel"), null)).toEqual({ type: "chart" });
    expect(partFor(chart("Column"), { type: "title" }, false)).toEqual({ type: "series", series: 0 });
    expect(partFor(chart("Treemap"), { type: "labels" })).toEqual({ type: "chart" });
    expect(labelPlaces(chart("Bar", { grouping: "Percent" }))).toEqual(["ctr", "inEnd", "inBase"]);
    expect([hasLog("Column", "value"), hasLog("Column", "category"), hasLog("Scatter", "category"), hasLog("BoxPlot", "value")]).toEqual([true, false, true, false]);
    expect([hasScale("Bubble", "category"), hasScale("Line", "category"), hasPointFormat("Area")]).toEqual([true, false, false]);
    expect([hasOverlap(chart("Bar")), hasOverlap(chart("Bar", { grouping: "Stacked" })), hasOverlap(chart("Line"))]).toEqual([true, false, false]);
  });

  it("adds a change to those already made", () => {
    let f = withSeries(null, 1, undefined, { fill: "accent1" });
    f = withSeries(f, 1, 4, { fill: "#FF0000" });
    f = withSeries(f, 1, 4, { line: "none" });
    f = withAxis(f, "value", { min: 3 });
    f = withGrid(f, "value", "major_grid", { show: false });
    f = withAxis(f, "value", { max: "Auto" });
    expect(f).toEqual({
      series: { 1: { fill: "accent1", points: { 4: { fill: "#FF0000", line: "none" } } } },
      value_axis: { min: 3, max: "Auto", major_grid: { show: false } },
    });
  });

  it("turns labels off with the last thing they say", () => {
    const c = chart("Pie", { data_labels: true, format: { labels: { format: "0.0" } } });
    const shares = withLabelPart(withLabelPart(c, { value: true }, "percent", true), { value: true, percent: true }, "value", false);
    expect(shares.format?.labels).toEqual({ format: "0.0", value: false, category: false, series: false, percent: true });
    const off = withLabelPart(shares, { value: false, percent: true }, "percent", false);
    expect([off.data_labels, off.format?.labels]).toEqual([false, { format: "0.0" }]);
  });

  it("names the colors of the workbook's theme", () => {
    const rows = themeSwatches(["#FFFFFF", "#000000", "#EEEEEE", "#111111", "#102030", "#ED7D31", "#A5A5A5", "#FFC000", "#5B9BD5", "#70AD47"]);
    expect(rows[0][4]).toEqual({ name: "accent1", color: "#102030" });
    expect(rows[1][4].name).toBe("accent1+80");
    expect(rows[5][4]).toEqual({ name: "accent1-50", color: "#081018" });
  });
});
