import { describe, expect, it } from "vitest";
import type { PivotDef } from "./api";
import { deleteCalculated, fieldInFormula, isCalculated, putCalculated, removeFieldValues, renameInFormula } from "./pivotCalc";

const def: PivotDef = {
  id: 0, source: { kind: "Range", range: "Sheet1!A1:C9" }, rows: ["지역"], columns: null,
  values: [{ field: "이익", agg: "Sum" }, { field: "매출", agg: "Sum" }, { field: "이익", agg: "Sum", show_as: { kind: "PercentOfTotal" } }],
  calculated: [{ name: "이익", formula: "매출 - 비용" }, { name: "이익률", formula: "이익 / 매출" }],
  sheet: 0, row: 1, col: 1, extent: [0, 0], sort: { value: 1, descending: true },
};

describe("pivot calculated fields", () => {
  it("quotes names that are not plain words", () => {
    expect(["매출", "단위 가격", "it's", "Q1", "a_b"].map(fieldInFormula)).toEqual(["매출", "'단위 가격'", "'it''s'", "'Q1'", "a_b"]);
  });

  it("renames a field in formulas without touching functions, text or longer names", () => {
    expect(renameInFormula(`이익+'이익'*이익률-이익(1)+"이익"/ '이익 률'`, "이익", "순 이익")).toBe(`'순 이익'+'순 이익'*이익률-이익(1)+"이익"/ '이익 률'`);
    expect(renameInFormula("'it''s'*2", "it's", "x")).toBe("'x'*2");
  });

  it("adds a field as a value and follows a new name", () => {
    const added = putCalculated(def, null, { name: " 두배 ", formula: "매출*2" });
    expect(added.values.at(-1)).toEqual({ field: "두배", agg: "Sum" });
    expect(isCalculated(added, "두배")).toBe(true);
    expect(isCalculated(added, "매출")).toBe(false);
    const renamed = putCalculated(def, "이익", { name: "순이익", formula: "매출 - 비용 * 1.1" });
    expect(renamed.calculated).toEqual([{ name: "순이익", formula: "매출 - 비용 * 1.1" }, { name: "이익률", formula: "'순이익' / 매출" }]);
    expect(renamed.values.map((v) => v.field)).toEqual(["순이익", "매출", "순이익"]);
    expect(putCalculated(def, "이익", { name: "이익", formula: "1" }).calculated![1]).toEqual(def.calculated![1]);
  });

  it("takes a field's values off, with the row order following", () => {
    expect(removeFieldValues(def, "이익").sort).toEqual({ value: 0, descending: true });
    const gone = deleteCalculated(def, "이익");
    expect(gone.values.map((v) => v.field)).toEqual(["매출"]);
    expect(gone.calculated!.map((c) => c.name)).toEqual(["이익률"]);
  });
});
