// 소계 of a pivot in its dialog: one setting per row field with a group.
import type { PivotDef } from "./api";

export type SubtotalAt = "" | "bottom" | "top";

export const SUBTOTALS: [SubtotalAt, string][] = [["", "소계 표시 안 함"], ["bottom", "그룹 하단에 소계"], ["top", "그룹 상단에 소계"]];

/** Only a row field with another after it has groups to total. */
export function hasGroups(def: PivotDef, field: string): boolean {
  const at = def.rows.indexOf(field);
  return at >= 0 && at < def.rows.length - 1;
}

export function subtotalAt(def: PivotDef, field: string): SubtotalAt {
  const s = def.subtotals?.find((x) => x.field === field);
  return s ? (s.top ? "top" : "bottom") : "";
}

export function setSubtotal(def: PivotDef, field: string, at: SubtotalAt): PivotDef {
  const rest = (def.subtotals ?? []).filter((x) => x.field !== field);
  return { ...def, subtotals: at ? [...rest, { field, top: at === "top" }] : rest };
}
