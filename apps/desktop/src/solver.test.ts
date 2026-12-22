import { describe, expect, it } from "vitest";
import { emptyModel, sameModel, solverMessage, solverNumber, tidyModel, type SolverStatus } from "./solver";

const value = { row: 1, col: 1, before: 0, value: 2 };

describe("solver results", () => {
  it("calls only a proven result optimal", () => {
    const all: SolverStatus[] = [
      "optimal", "satisfied", "local", "stalled", "infeasible", "notFound", "unbounded", "diverges",
      "notLinear", "cellError", "timeLimit", "iterationLimit", "numerical", "notRecalculated",
    ];
    const titles = all.map((status) => solverMessage({ status, cell: null, values: [value] }).title);
    expect(titles.filter((t) => t.includes("최적해를 찾았"))).toEqual([titles[0]]);
    expect(new Set(titles).size).toBe(all.length);
  });

  it("says after a limit whether there is a solution, and that it is not confirmed", () => {
    for (const status of ["timeLimit", "iterationLimit"] as const) {
      expect(solverMessage({ status, cell: null, values: [value] }).detail).toContain("최적해인지는 확인되지 않았습니다");
      expect(solverMessage({ status, cell: null, values: [] }).detail).toContain("해가 없다는 뜻은 아닙니다");
    }
  });

  it("names the cell that is not linear", () => {
    expect(solverMessage({ status: "notLinear", cell: "$B$2", values: [] }).title).toContain("$B$2");
  });
});

describe("solver model", () => {
  it("drops blank rows and the right side of whole-number rows", () => {
    const m = tidyModel({
      ...emptyModel(0, " C1 "),
      constraints: [
        { left: " A1:A3 ", op: "int", right: "9" },
        { left: "", op: "le", right: "4" },
        { left: "B1", op: "le", right: " 4 " },
      ],
      max_seconds: 0,
      max_iterations: Number.NaN,
    });
    expect(m.objective).toBe("C1");
    expect(m.constraints).toEqual([
      { left: "A1:A3", op: "int", right: "" },
      { left: "B1", op: "le", right: "4" },
    ]);
    expect([m.max_seconds, m.max_iterations]).toEqual([1, 1]);
  });

  it("compares models by what they mean", () => {
    expect(sameModel(emptyModel(0, "A1"), emptyModel(0, "A1 "))).toBe(true);
    expect(sameModel(emptyModel(0), emptyModel(1))).toBe(false);
  });

  it("shows values without rounding noise", () => {
    expect(solverNumber(0.1 + 0.2)).toBe("0.3");
    expect(solverNumber(null)).toBe("");
  });
});
