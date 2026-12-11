import { describe, expect, it } from "vitest";
import type { AuditFinding, CompareReport, SheetDiff } from "./api";
import { colName, diffAnchor, flatDiffs, groupFindings, pairedRow, rowSegments, sheetDiffCount, sheetRef, sideKey, visibleDiffs, windowStart } from "./compare";

const counts = { added: 1, removed: 0, values: 1, formulas: 0, formula_to_constant: 0, constant_to_formula: 0, formats: 1, inserted_rows: 1, deleted_rows: 0, inserted_cols: 1, deleted_cols: 0, rules: 0 };
const sheet: SheetDiff = {
  name: "S",
  status: "changed",
  inserted_rows: [3],
  deleted_rows: [],
  inserted_cols: [2],
  deleted_cols: [],
  aligned: true,
  row_runs: [[1, 1, 2], [3, 4, 2]],
  col_runs: [[1, 1, 1], [2, 3, 2]],
  counts,
  cells: [
    { kind: "added", col: 1, cell: "A3", new: { row: 3, col: 1, input: "new", value: "new" } },
    { kind: "value_changed", col: 3, cell: "C5", old: { row: 4, col: 2, input: "3", value: "3" }, new: { row: 5, col: 3, input: "30", value: "30" } },
    { kind: "format_changed", col: 1, cell: "A1", old: { row: 1, col: 1, input: "x", value: "x" }, new: { row: 1, col: 1, input: "x", value: "x" }, format: ["font"] },
  ],
};

describe("compare helpers", () => {
  it("pairs rows through the runs", () => {
    expect(pairedRow(sheet.row_runs, "new", 2)).toBe(2);
    expect(pairedRow(sheet.row_runs, "new", 5)).toBe(4);
    expect(pairedRow(sheet.row_runs, "new", 3)).toBeNull();
    expect(pairedRow(sheet.row_runs, "old", 3)).toBe(4);
    // Below both sheets: the last run's offset.
    expect(pairedRow(sheet.row_runs, "new", 9)).toBe(8);
    expect(pairedRow(sheet.row_runs, "old", 9)).toBe(10);
    expect(pairedRow(sheet.row_runs, "new", 9, [9])).toBeNull();
    expect(pairedRow([], "new", 7)).toBe(7);
  });

  it("splits rows into segments to read", () => {
    expect(rowSegments([1, 2, null, 3, 4, 8, 9])).toEqual([[1, 4], [8, 9]]);
    expect(rowSegments([null])).toEqual([]);
  });

  it("hides format-only differences when asked", () => {
    expect(visibleDiffs(sheet, true)).toHaveLength(3);
    expect(visibleDiffs(sheet, false).map((d) => d.cell)).toEqual(["A3", "C5"]);
    expect(sheetDiffCount(sheet, true)).toBe(3);
    expect(sheetDiffCount(sheet, false)).toBe(2);
    const report: CompareReport = { sheets: [sheet, { ...sheet, name: "T" }], rules: [], counts, truncated: false };
    expect(flatDiffs(report, false).map((f) => [f.sheet, f.diff.cell])).toEqual([[0, "A3"], [0, "C5"], [1, "A3"], [1, "C5"]]);
  });

  it("anchors removed cells on the old side", () => {
    expect(diffAnchor(sheet.cells[1])).toEqual({ side: "new", row: 5, col: 3 });
    expect(diffAnchor({ kind: "removed", col: 1, cell: "A7", old: { row: 7, col: 1, input: "a", value: "a" } })).toEqual({ side: "old", row: 7, col: 1 });
  });

  it("pairs columns and marks each side at its own column", () => {
    expect(pairedRow(sheet.col_runs, "new", 3)).toBe(2);
    expect(pairedRow(sheet.col_runs, "new", 2, sheet.inserted_cols)).toBeNull();
    expect(pairedRow(sheet.col_runs, "old", 2)).toBe(3);
    expect(sideKey(sheet.cells[1], "old")).toBe("4:2");
    expect(sideKey(sheet.cells[1], "new")).toBe("5:3");
    expect(sideKey(sheet.cells[0], "old")).toBeNull();
  });

  it("names columns, windows and references", () => {
    expect([colName(1), colName(26), colName(27), colName(703)]).toEqual(["A", "Z", "AA", "AAA"]);
    expect(windowStart(2, 1, 12, 8)).toEqual({ row: 1, col: 1 });
    expect(windowStart(40, 10, 12, 8)).toEqual({ row: 36, col: 8 });
    expect(sheetRef("Bob's", "B5")).toBe("'Bob''s'!B5");
  });

  it("groups audit findings by kind in display order", () => {
    const f = (kind: AuditFinding["kind"], cell: string): AuditFinding => ({ kind, sheet: 0, sheet_name: "S", row: 1, col: 1, cell, input: "=1", detail: "" });
    const g = groupFindings([f("blank_reference", "A1"), f("ref_error", "B1"), f("blank_reference", "C1")]);
    expect(g.map((x) => [x.kind, x.items.length])).toEqual([["ref_error", 1], ["blank_reference", 2]]);
  });
});
