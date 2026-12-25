import type { Range, ShiftHow, TableView } from "./api";

/** What the 삽입 and 삭제 dialogs ask. */
export type MoveMode = "insert" | "delete" | "copy" | "cut";

/** Whole rows, whole columns, or cells. */
export function selectionKind(ranges: Range[], size: { rows: number; cols: number }): "rows" | "columns" | "cells" {
  if (ranges.every((r) => r.r0 === 1 && r.r1 >= size.rows)) return "columns";
  if (ranges.every((r) => r.c0 === 1 && r.c1 >= size.cols)) return "rows";
  return "cells";
}

/** The choice a dialog starts with: a tall selection moves cells sideways, like Excel's guess. */
export function startChoice(r: Range): ShiftHow {
  return r.r1 - r.r0 > r.c1 - r.c0 ? "horizontal" : "vertical";
}

/** The table the whole range is in. */
export function tableAround(tables: TableView[], r: Range): TableView | null {
  return tables.find(({ range: t }) => r.r0 >= t.r0 && r.r1 <= t.r1 && r.c0 >= t.c0 && r.c1 <= t.c1) ?? null;
}

export function moveChoices(mode: MoveMode): [ShiftHow, string][] {
  const way: [ShiftHow, string][] =
    mode === "delete"
      ? [["horizontal", "셀을 왼쪽으로 밀기"], ["vertical", "셀을 위로 밀기"]]
      : [["horizontal", "셀을 오른쪽으로 밀기"], ["vertical", "셀을 아래로 밀기"]];
  return mode === "copy" || mode === "cut" ? way : [...way, ["rows", "행 전체"], ["columns", "열 전체"]];
}
