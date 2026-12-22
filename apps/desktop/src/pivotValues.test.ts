import { describe, expect, it } from "vitest";
import type { PivotDef } from "./api";
import { baseFields, dropLostBases, duplicateValue, removeValue, setShowAs, showAsFromKey, showAsKey } from "./pivotValues";

const def: PivotDef = {
  id: 0, source: { kind: "Range", range: "Sheet1!A1:C9" }, rows: ["지역"], columns: "월",
  values: [{ field: "금액", agg: "Sum" }, { field: "수량", agg: "Sum" }],
  sheet: 0, row: 1, col: 1, extent: [0, 0], sort: { value: 1, descending: true },
};

describe("pivot values shown as something else", () => {
  it("keeps each setting through the select's value", () => {
    for (const s of [null, { kind: "PercentOfTotal" }, { kind: "PercentOfColumn" }, { kind: "PercentOfRow" }, { kind: "PercentOfParentRow" }, { kind: "PercentOfParentColumn" }, { kind: "RunningTotal", field: "a:b" }] as const) {
      expect(showAsFromKey(showAsKey(s))).toEqual(s);
    }
    expect(showAsKey(undefined)).toBe("");
    expect(baseFields(def)).toEqual(["지역", "월"]);
    expect(setShowAs(def, 1, "PercentOfRow").values).toEqual([def.values[0], { ...def.values[1], show_as: { kind: "PercentOfRow" } }]);
  });

  it("adds a value twice and removes one, with the row order following its value", () => {
    const two = duplicateValue(setShowAs(def, 0, "PercentOfTotal"), 0);
    expect(two.values.map((v) => [v.field, showAsKey(v.show_as)])).toEqual([["금액", "PercentOfTotal"], ["금액", ""], ["수량", ""]]);
    expect(two.sort).toEqual({ value: 2, descending: true });
    expect(removeValue(two, 1).sort).toEqual({ value: 1, descending: true });
    expect(removeValue(two, 2).sort).toBeNull();
  });

  it("drops a running total whose field left the rows and columns", () => {
    const run = setShowAs(def, 0, "run:월");
    expect(dropLostBases(run)).toBe(run);
    expect(dropLostBases({ ...run, columns: null }).values[0].show_as).toBeNull();
  });
});
