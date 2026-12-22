import { describe, expect, it } from "vitest";
import type { PivotDef } from "./api";
import { SUBTOTALS, hasGroups, setSubtotal, subtotalAt } from "./pivotSubtotals";

const def: PivotDef = {
  id: 0, source: { kind: "Range", range: "Sheet1!A1:C9" }, rows: ["지역", "상품"], columns: "월",
  values: [{ field: "금액", agg: "Sum" }], sheet: 0, row: 1, col: 1, extent: [0, 0],
};

describe("pivot subtotals", () => {
  it("are for row fields with another field inside", () => {
    expect(["지역", "상품", "월"].map((f) => hasGroups(def, f))).toEqual([true, false, false]);
    expect(hasGroups({ ...def, rows: ["지역"] }, "지역")).toBe(false);
  });

  it("are set for each field, and are off in pivots without the setting", () => {
    expect(subtotalAt(def, "지역")).toBe("");
    for (const [at] of SUBTOTALS) expect(subtotalAt(setSubtotal(def, "지역", at), "지역")).toBe(at);
    const two = setSubtotal(setSubtotal(def, "지역", "top"), "상품", "bottom");
    expect(two.subtotals).toEqual([{ field: "지역", top: true }, { field: "상품", top: false }]);
    expect(setSubtotal(two, "지역", "").subtotals).toEqual([{ field: "상품", top: false }]);
  });
});
