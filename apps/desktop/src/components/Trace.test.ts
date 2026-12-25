import { describe, expect, it } from "vitest";
import { canStepIn, stepParts } from "./Trace";

describe("수식 계산 display", () => {
  it("underlines the next part and italicises the last result", () => {
    const prev = { text: "=IF(\u0002A1\u0003>2,1,0)", value: "3" };
    const cur = { text: "=IF(\u00023>2\u0003,1,0)", value: "TRUE" };
    const parts = stepParts(cur, prev);
    expect(parts.map((p) => p.text).join("")).toBe("=IF(3>2,1,0)");
    expect(parts.filter((p) => p.under).map((p) => p.text).join("")).toBe("3>2");
    expect(parts.filter((p) => p.italic).map((p) => p.text).join("")).toBe("3");
    expect(stepParts({ text: "=14", value: "14" }).map((p) => p.under)).toEqual([false]);
  });
});

describe("수식 계산 들어가기", () => {
  const target = { sheet: 0, row: 6, col: 1, constant: null };
  const steps = [{ text: "=\u0002A6\u0003", value: "1", target }, { text: "=1", value: "1" }];
  const frame = { sheet: 0, row: 1, col: 8, steps, i: 0 };
  it("is offered for a reference to a cell that is not open yet", () => {
    expect(canStepIn([frame])).toBe(true);
    expect(canStepIn([{ ...frame, row: 6, col: 1 }, frame])).toBe(false);
    expect(canStepIn([{ ...frame, i: 1 }])).toBe(false);
    expect(canStepIn([])).toBe(false);
  });
});
