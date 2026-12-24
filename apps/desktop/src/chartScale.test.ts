import { describe, expect, it } from "vitest";
import { along, axisScale, dashArray, gridLine, minorTicksOf, ticksOf } from "./chartScale";

const step = (span: number) => span / 5;

describe("axis scales", () => {
  it("counts a logarithmic axis in powers of its base", () => {
    const s = axisScale({ min: 0, max: 2000, step: 500 }, { log: 10 }, step, 3, 1500);
    expect(ticksOf(s)).toEqual([1, 10, 100, 1000, 10000]);
    expect(along(s, 100)).toBeCloseTo(0.5);
    // Zero and what is below have no place there.
    expect([along(s, 0), along(s, -5)]).toEqual([0, 0]);
    expect(minorTicksOf(s).slice(0, 4)).toEqual([2, 3, 4, 5]);
    expect(ticksOf(axisScale({ min: 0, max: 2000, step: 500 }, { log: 10 }, step, 1000, 1000))).toEqual([1000, 10000]);
    expect(ticksOf(axisScale({ min: 0, max: 1, step: 1 }, { log: 2, min: 1, max: 8 }, step, Infinity, 0))).toEqual([1, 2, 4, 8]);
  });

  it("keeps the automatic scale without formatting", () => {
    const auto = { min: 0, max: 10, step: 5 };
    expect(axisScale(auto, undefined, step, 0, 10)).toBe(auto);
    expect(axisScale(auto, { reversed: true }, step, 0, 10)).toEqual({ ...auto, reversed: true });
    expect(minorTicksOf(auto)).toEqual([1, 2, 3, 4, 6, 7, 8, 9]);
  });

  it("draws gridlines only when shown", () => {
    expect(gridLine(undefined, true, "#D9D9D9", 2)).toEqual({ stroke: "#D9D9D9", strokeWidth: 2, strokeDasharray: undefined });
    expect(gridLine(undefined, false, "#D9D9D9", 1)).toBeNull();
    expect(gridLine({ show: false }, true, "#D9D9D9", 1)).toBeNull();
    expect(gridLine({ show: true, color: "#FF0000", width: 2, dash: "dash" }, false, "#D9D9D9", 1)).toEqual({ stroke: "#FF0000", strokeWidth: 2, strokeDasharray: "8 6" });
    expect(dashArray("solid", 1)).toBeUndefined();
  });
});
