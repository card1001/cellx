import { describe, expect, it } from "vitest";
import type { SeriesOptions } from "./api";
import { consolidateMessage, seriesInputs, withReference } from "./components/RangeTools";

const series = (part: Partial<SeriesOptions>): SeriesOptions => ({ by_columns: true, kind: "linear", unit: "day", step: "1", stop: "", trend: false, ...part });

describe("series dialog", () => {
  it("enables only the inputs the type uses", () => {
    expect(seriesInputs(series({}))).toEqual({ trend: true, unit: false, step: true, stop: true });
    expect(seriesInputs(series({ kind: "growth", trend: true }))).toEqual({ trend: true, unit: false, step: false, stop: false });
    // A trend tick left from another type does not switch off the date step.
    expect(seriesInputs(series({ kind: "date", trend: true }))).toEqual({ trend: false, unit: true, step: true, stop: true });
    expect(seriesInputs(series({ kind: "auto_fill" }))).toEqual({ trend: false, unit: false, step: false, stop: false });
  });
});

describe("consolidate dialog", () => {
  it("adds a reference once", () => {
    expect(withReference([], "  ")).toEqual([]);
    expect(withReference(["Sheet1!A1:B2"], " sheet1!a1:b2 ")).toEqual(["Sheet1!A1:B2"]);
    expect(withReference(["Sheet1!A1:B2"], "Sheet2!A1:B2")).toEqual(["Sheet1!A1:B2", "Sheet2!A1:B2"]);
  });

  it("reports the result, what it replaced and what it left out", () => {
    const stats = { passes: 1, bridge_calls: 0, bridge_cache_hits: 0, calc_ms: 0, bridge_ms: 0 };
    const range = { r0: 2, c0: 2, r1: 5, c1: 28 };
    expect(consolidateMessage({ range, overwritten: 0, unlabeled: 0, stats })).toBe("통합 결과: B2:AB5");
    expect(consolidateMessage({ range, overwritten: 3, unlabeled: 1, stats })).toBe("통합 결과: B2:AB5 · 덮어쓴 셀: 3 · 레이블이 없어 뺀 값: 1");
  });
});
