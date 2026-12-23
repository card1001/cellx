import { describe, expect, it, vi } from "vitest";
import type { PivotCell } from "../api";
import { pivotCellMenu, toggled, tooLargeMessage } from "./PivotGroups";

const cell: PivotCell = { pivot: 1, kind: "label", field: "지역", item: "서울", expandable: true, collapsed: true, groups: true };

describe("pivot groups", () => {
  it("offers expanding a collapsed item, its field and everything", () => {
    const change = vi.fn();
    const items = pivotCellMenu(cell, change, () => {});
    expect(items.map((i) => ("label" in i ? i.label : ""))).toEqual(["확장", "전체 필드 확장", "전체 필드 축소", "모두 확장", "모두 축소"]);
    (items[0] as { onClick(): void }).onClick();
    expect(change).toHaveBeenCalledWith(toggled("지역", "서울", true));
    expect(change.mock.calls[0][0]).toEqual({ kind: "Item", field: "지역", item: "서울", collapsed: false });
  });

  it("offers the source rows on values and nothing outside pivots", () => {
    const value: PivotCell = { ...cell, kind: "value", field: null, item: null, groups: false };
    const drill = vi.fn();
    const items = pivotCellMenu(value, () => {}, drill);
    expect(items).toHaveLength(1);
    (items[0] as { onClick(): void }).onClick();
    expect(drill).toHaveBeenCalled();
    expect(pivotCellMenu(null, () => {}, drill)).toEqual([]);
  });

  it("names the total count of rows that do not fit", () => {
    expect(tooLargeMessage({ kind: "TooLarge", rows: 250000, limit: 100000, data_sheet: false })).toContain((250000).toLocaleString());
  });
});
