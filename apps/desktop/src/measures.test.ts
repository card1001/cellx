import { describe, expect, it } from "vitest";
import type { PivotDef } from "./api";
import { groupMeasures, toggleMeasure } from "./measures";

const def: PivotDef = { id: 0, source: { kind: "Model" }, rows: [], columns: null, values: [{ field: "sales[amount]", agg: "Sum" }], sheet: 0, row: 1, col: 1, extent: [0, 0], sort: { value: 1, descending: true } };

describe("data model measures", () => {
  it("adds a measure as a pivot value and removes it, dropping the sort by position", () => {
    const on = toggleMeasure(def, "매출", true);
    expect(on.values[1]).toEqual({ field: "매출", agg: "Sum", measure: "매출" });
    expect(on.sort).toEqual(def.sort);
    const off = toggleMeasure(on, "매출", false);
    expect(off.values).toEqual(def.values);
    expect(off.sort).toBeNull();
  });

  it("groups measures by home table", () => {
    const m = (name: string, table: string) => ({ name, table, expression: "1", decimals: null });
    expect(groupMeasures([m("a", "sales"), m("b", "stock"), m("c", "sales")]).map((g) => [g.table, g.measures.map((x) => x.name)])).toEqual([["sales", ["a", "c"]], ["stock", ["b"]]]);
  });
});
