import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import type { WatchView } from "../api";
import { forecastOptions, forecastRanges } from "./ForecastDialog";
import { pickWatches, watchKey, WatchTable } from "./WatchPanel";

const watch = (row: number, more: Partial<WatchView> = {}): WatchView => ({ sheet: 0, row, col: 2, sheet_name: "매출", cell: `B${row}`, name: "", value: "", formula: "", ...more });

describe("watch window", () => {
  const list = [watch(1), watch(2, { name: "합계", value: "1,234", formula: "=SUM(B3:B9)" }), watch(3), watch(4)];
  const keys = list.map(watchKey);

  it("shows sheet, cell, name, value and formula, and marks what is picked", () => {
    const html = renderToStaticMarkup(<WatchTable list={list} picked={new Set([keys[1]])} onPick={() => {}} onGo={() => {}} />);
    for (const text of ["매출", "B2", "합계", "1,234", "=SUM(B3:B9)"]) expect(html).toContain(`>${text}<`);
    expect(html.match(/aria-selected="true"/g)).toHaveLength(1);
  });

  it("picks one, toggles with Ctrl and extends with Shift", () => {
    expect([...pickWatches(list, new Set([keys[0]]), keys[0], keys[2], false, false)]).toEqual([keys[2]]);
    expect([...pickWatches(list, new Set([keys[0]]), keys[0], keys[2], true, false)]).toEqual([keys[0], keys[2]]);
    expect([...pickWatches(list, new Set([keys[0], keys[2]]), keys[2], keys[0], true, false)]).toEqual([keys[2]]);
    expect([...pickWatches(list, new Set(), keys[3], keys[1], false, true)]).toEqual(keys.slice(1));
    // The watch picked last is gone.
    expect([...pickWatches(list, new Set(), "9:9:9", keys[1], false, true)]).toEqual([keys[1]]);
  });
});

describe("forecast sheet options", () => {
  it("takes the first two columns, or rows of a wide block", () => {
    expect(forecastRanges({ r0: 1, c0: 1, r1: 20, c1: 3 })).toEqual({ timeline: "$A$1:$A$20", values: "$B$1:$B$20" });
    expect(forecastRanges({ r0: 2, c0: 1, r1: 3, c1: 12 })).toEqual({ timeline: "$A$2:$L$2", values: "$A$3:$L$3" });
    expect(forecastRanges({ r0: 1, c0: 4, r1: 9, c1: 4 })).toEqual({ timeline: "$D$1:$D$9", values: "" });
  });

  const form = { timeline: "A1:A9", values: " B1:B9 ", end: "2027-01-01", confidence: "95", auto: true, season: "" };
  it("reads the confidence level and the season", () => {
    expect(forecastOptions(form)).toEqual({ timeline: "A1:A9", values: "B1:B9", end: "2027-01-01", confidence: 0.95, seasonality: null });
    expect(forecastOptions({ ...form, confidence: "99.7", auto: false, season: "12" })).toMatchObject({ confidence: 0.997, seasonality: 12 });
    expect(forecastOptions({ ...form, auto: false, season: "0" })).toMatchObject({ seasonality: 0 });
  });

  it("refuses what the formulas would refuse", () => {
    for (const bad of [{ confidence: "0" }, { confidence: "100" }, { confidence: "" }, { auto: false, season: "" }, { auto: false, season: "2.5" }, { auto: false, season: "8761" }]) {
      expect(forecastOptions({ ...form, ...bad })).toHaveProperty("error");
    }
  });
});
