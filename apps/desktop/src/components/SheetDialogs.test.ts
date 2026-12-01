import { describe, expect, it } from "vitest";
import { parseIteration } from "./SheetDialogs";

describe("iterative calculation limits", () => {
  it("takes Excel's range of iterations and a maximum change of 0 or more", () => {
    expect(parseIteration("100", "0.001")).toEqual({ count: 100, delta: 0.001 });
    expect(parseIteration(" 32767 ", "0")).toEqual({ count: 32767, delta: 0 });
    expect(parseIteration("1", "1e-6")).toEqual({ count: 1, delta: 0.000001 });
  });

  it("refuses what Excel refuses", () => {
    expect(parseIteration("0", "0.001")).toHaveProperty("error");
    expect(parseIteration("32768", "0.001")).toHaveProperty("error");
    expect(parseIteration("2.5", "0.001")).toHaveProperty("error");
    expect(parseIteration("", "0.001")).toHaveProperty("error");
    expect(parseIteration("100", "-0.1")).toHaveProperty("error");
    expect(parseIteration("100", "")).toHaveProperty("error");
    expect(parseIteration("100", "abc")).toHaveProperty("error");
  });
});
